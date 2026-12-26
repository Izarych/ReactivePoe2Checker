"""Package only application files; dist can contain the user's settings."""
import hashlib
import re
import tomllib
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
dist = root / "dist"
version = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
if not re.fullmatch(r"\d+\.\d+\.\d+", version):
    raise ValueError(f"Expected a stable version, got {version}")
target = dist / f"ReactivePoe2Checker-v{version}-win-x64.zip"
models = sorted((root / "market").glob("*.gz"))
if not models:
    raise ValueError("Missing price snapshot")
with zipfile.ZipFile(target, "w", compression=zipfile.ZIP_DEFLATED) as archive:
    for name in ["ReactivePoe2Checker.exe", "NOTICE.txt", "market/index.json"]:
        archive.write(dist / name, name)
    for model in models:
        archive.write(model, f"market/{model.name}", compress_type=zipfile.ZIP_STORED)
with zipfile.ZipFile(target) as archive:
    if bad := archive.testzip():
        raise ValueError(f"Archive verification failed for {bad}")
print(f"{target.name}  SHA-256: {hashlib.sha256(target.read_bytes()).hexdigest()}")
