//! Convert only StashSage's numeric samples. Never extract paths or load
//! executable models from the archive. Format matches tools/prices.py.
use super::{Guide, League, Result};
use crate::{
    item::trade_ids,
    market::{Row, Samples},
};
use flate2::{Compression, write::GzEncoder};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::Path,
};
use zip::ZipArchive;

#[derive(Deserialize)]
struct Pack {
    schema_version: u32,
    feature_pipeline_version: u32,
    pilot_only: bool,
    league: League,
    models: Vec<String>,
}

#[derive(Deserialize)]
struct Model {
    knn: Matrix,
}

#[derive(Deserialize)]
struct Matrix {
    rows: usize,
    features: Vec<String>,
    scale: Vec<f64>,
    mean: Vec<f64>,
    sqrt_weights: Vec<f64>,
    #[serde(default)]
    training_conversion_snapshot: serde_json::Value,
}

fn read(zip: &mut ZipArchive<File>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = zip.by_name(name)?;
    let size = file.size();
    if size > limit {
        return Err("Oversized model entry".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err("Invalid model entry size".into());
    }
    Ok(bytes)
}

pub(super) fn convert(
    archive: &Path,
    league: &League,
    guide: &Guide,
    stage: &Path,
) -> Result<HashMap<String, f64>> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    let root = format!("assets/models/{}/", league.id);
    let info: Pack =
        serde_json::from_slice(&read(&mut zip, &format!("{root}manifest.json"), 1 << 20)?)?;
    if info.schema_version != 1
        || info.feature_pipeline_version != 1
        || info.pilot_only
        || info.league != *league
        || !(1..=160).contains(&info.models.len())
    {
        return Err("Incompatible market snapshot".into());
    }
    let ids = trade_ids();
    let mut divine_rates = HashMap::new();
    let mut budget = 512 << 20;
    for key in info.models {
        if key.is_empty()
            || key.len() > 80
            || !key
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
            || !guide.covers(&key)
        {
            return Err("Unknown equipment model".into());
        }
        let path = format!("{root}{key}/");
        let model: Model =
            serde_json::from_slice(&read(&mut zip, &format!("{path}model.json"), 1 << 20)?)?;
        if let Some(rate) = model.knn.divine_rate(&league.league) {
            divine_rates.insert(key.clone(), rate);
        }
        let prices = read(&mut zip, &format!("{path}prices.f32"), 400_000)?;
        let data = read(&mut zip, &format!("{path}knn.f32"), budget.min(48 << 20))?;
        budget -= data.len() as u64;
        let samples = model.knn.samples(&ids, &prices, &data)?;
        let raw = serde_json::to_vec(&samples)?;
        if raw.len() > 32 << 20 {
            return Err("Oversized market category".into());
        }
        let file = File::create_new(stage.join(format!("{key}.gz")))?;
        let mut gz = GzEncoder::new(file, Compression::fast());
        gz.write_all(&raw)?;
        gz.finish()?;
    }
    Ok(divine_rates)
}

impl Matrix {
    fn divine_rate(&self, league: &str) -> Option<f64> {
        let snapshot = &self.training_conversion_snapshot;
        let rates = &snapshot["conversions"];
        if snapshot["schema_version"] != 1
            || rates["league"] != league
            || rates["exalted"].as_f64() != Some(1.)
        {
            return None;
        }
        rates["divine"]
            .as_f64()
            .filter(|v| v.is_finite() && *v > 0.)
    }

    fn samples(
        &self,
        ids: &HashMap<String, Vec<String>>,
        prices: &[u8],
        data: &[u8],
    ) -> Result<Samples> {
        let width = self.features.len();
        if !(1..=512).contains(&width)
            || !(1..=100_000).contains(&self.rows)
            || self.scale.len() != width
            || self.mean.len() != width
            || self.sqrt_weights.len() != width
            || prices.len() != 4 * self.rows
            || data.len() != 4 * self.rows * width
        {
            return Err("Invalid price matrix dimensions".into());
        }
        let mut columns = HashMap::new();
        let mut params = vec![];
        for (i, feature) in self.features.iter().enumerate() {
            let name = feature.trim().to_lowercase().replace("+#", "#");
            if let Some(keys) = ids.get(&name) {
                columns.extend(keys.iter().map(|k| (k.clone(), i as u16)));
            }
            if self.sqrt_weights[i] != 0. {
                params.push((i, self.scale[i] / self.sqrt_weights[i], self.mean[i]));
            }
        }
        let decode = |row: &[u8], i: usize| {
            f32::from_le_bytes(row[4 * i..4 * i + 4].try_into().unwrap()) as f64
        };
        let round = |value: f64| (value * 1000.).round() / 1000.;
        let mut rows = Vec::with_capacity(self.rows);
        for (&price, row) in prices
            .as_chunks::<4>()
            .0
            .iter()
            .zip(data.chunks_exact(4 * width))
        {
            let price = f32::from_le_bytes(price) as f64;
            if !price.is_finite() {
                return Err("Invalid price".into());
            }
            if price <= 0. {
                continue;
            }
            let mut stats = vec![];
            for &(i, scale, mean) in &params {
                let value = decode(row, i) * scale + mean;
                if !value.is_finite() || value.abs() > 1e9 {
                    return Err("Invalid modifier".into());
                }
                if value.abs() > 0.0005 {
                    stats.push((i as u16, round(value)));
                }
            }
            if stats.len() > 64 {
                return Err("Invalid modifier count".into());
            }
            rows.push(Row(round(price), stats));
        }
        if columns.is_empty() || rows.is_empty() || params.is_empty() {
            return Err("No compatible price data".into());
        }
        Ok(Samples(columns, rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_columns_by_name_and_rejects_bad_data() {
        let matrix = Matrix {
            features: vec!["other".into(), "+# to maximum Life".into()],
            rows: 1,
            scale: vec![1., 2.],
            sqrt_weights: vec![1., 0.5],
            mean: vec![0., 100.],
            training_conversion_snapshot: serde_json::json!({
                "schema_version":1,
                "conversions":{"league":"One","exalted":1,"divine":336.42}
            }),
        };
        assert_eq!(matrix.divine_rate("One"), Some(336.42));
        assert_eq!(matrix.divine_rate("Two"), None);
        let ids = HashMap::from([("# to maximum life".into(), vec!["explicit.life".into()])]);
        let prices = 55.5f32.to_le_bytes();
        let bytes = [0f32.to_le_bytes(), 5f32.to_le_bytes()].concat();
        let samples = matrix.samples(&ids, &prices, &bytes).unwrap();
        assert_eq!(samples.0["explicit.life"], 1);
        assert_eq!(samples.1[0].0, 55.5);
        assert_eq!(samples.1[0].1, [(1, 120.)]);
        assert!(matrix.samples(&ids, &prices, &bytes[..7]).is_err());
        assert!(
            matrix
                .samples(&ids, &f32::NAN.to_le_bytes(), &bytes)
                .is_err()
        );
    }
}
