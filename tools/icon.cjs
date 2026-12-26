// Optional asset rebuild with @resvg/resvg-js 2.6.2.
const fs = require('node:fs');
const { Resvg } = require('@resvg/resvg-js');
const svg = fs.readFileSync('assets/mark.svg', 'utf8').replace('divine.png',
    `data:image/png;base64,${fs.readFileSync('assets/divine.png').toString('base64')}`);
const sizes = [16, 24, 32, 48, 64, 128, 256];
const header = Buffer.alloc(6 + sizes.length * 16);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(sizes.length, 4);
let offset = header.length;
const images = sizes.map((width, i) => {
    const render = new Resvg(svg, {fitTo: {mode: 'width', value: width}}).render();
    const png = render.asPng();
    if (width === 256) fs.writeFileSync('assets/mark.png', png);
    if (width === 128) fs.writeFileSync('assets/portrait.rgba', render.pixels);
    if (width === 64) fs.writeFileSync('assets/mark.rgba', render.pixels);
    const p = 6 + 16 * i;
    header[p] = header[p+1] = width % 256;
    header.writeUInt16LE(1, p + 4);
    header.writeUInt16LE(32, p + 6);
    header.writeUInt32LE(png.length, p + 8);
    header.writeUInt32LE(offset, p + 12);
    offset += png.length;
    return png;
});
fs.writeFileSync('assets/mark.ico', Buffer.concat([header, ...images]));
