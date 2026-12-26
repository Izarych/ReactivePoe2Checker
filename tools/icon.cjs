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

// Keep the mascot square inside the tall Inno Setup welcome panel.
const panel = `<svg xmlns="http://www.w3.org/2000/svg" width="492" height="942" viewBox="0 0 328 628">
  <defs>
    <radialGradient id="glow"><stop stop-color="#513747"/><stop offset="1" stop-color="#17151e"/></radialGradient>
  </defs>
  <rect width="328" height="628" fill="url(#glow)"/>
  <g fill="none" stroke="#f6ca7d" stroke-opacity=".4">
    <path d="M164 14L314 164V464L164 614L14 464V164Z"/>
    <circle cx="164" cy="314" r="141"/>
    <path d="M164 63V133M164 495V565"/>
  </g>
  <path fill="#f6ca7d" d="M164 128l5 13 13 5-13 5-5 13-5-13-13-5 13-5zM164 464l5 13 13 5-13 5-5 13-5-13-13-5 13-5z"/>
  <g transform="translate(36 186)">${svg}</g>
</svg>`;
fs.writeFileSync('assets/wizard.png', new Resvg(panel).render().asPng());
