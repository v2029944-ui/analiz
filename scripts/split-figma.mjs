import fs from "node:fs";

// Marked-up revisions of screens whose approved frames stay in the export.
const designFileKey = "GO7fSP2evTM2BYDDinyrTv";
const retiredFrames = new Set([
  "140:1378", "140:1497", "140:1676",
  "141:1103", "141:1226", "141:1294", "141:1342", "141:1385",
  "141:1441", "141:1482", "141:1529", "141:1578", "141:1701",
  "141:1804", "141:1934", "141:2023", "141:2137", "141:2203",
  "141:2247", "141:2288", "141:2342", "141:2381", "141:2426",
]);

function writeIndex(index) {
  fs.writeFileSync("design/index.json", JSON.stringify(index, null, 2));
}

function pruneRetiredFrames() {
  const index = JSON.parse(fs.readFileSync("design/index.json", "utf8"));
  if (index.file !== "Анализ работ — экраны приложения") {
    throw new Error("The retired frame list applies to the application design export");
  }
  const retained = index.screens.filter(screen => !retiredFrames.has(screen.id));
  const retired = index.screens.filter(screen => retiredFrames.has(screen.id));
  const retainedSlugs = new Set(retained.map(screen => screen.slug));
  for (const { slug } of retired) {
    const replacement = slug.replace(/-кнопки-новая-версия$/u, "-кнопки-исправлено");
    if (replacement === slug || !/^[\p{L}\p{N}-]+$/u.test(slug) || !retainedSlugs.has(replacement)
        || !fs.existsSync(`design/figma/screens/${replacement}.json`)
        || !fs.existsSync(`design/screens/${replacement}.png`)) {
      throw new Error(`Missing approved replacement for ${slug}`);
    }
  }
  for (const { slug } of retired) {
    fs.rmSync(`design/figma/screens/${slug}.json`, { force: true });
    fs.rmSync(`design/screens/${slug}.png`, { force: true });
  }
  writeIndex({ ...index, screens: retained });
  console.log(`Pruned ${retired.length} retired frames`);
}

if (process.argv[2] === "--prune-retired") {
  pruneRetiredFrames();
  process.exit(0);
}

const token = process.env.FIGMA_TOKEN;
const fileKey = process.env.FILE_KEY;
const pageFilter = (process.env.PAGE_FILTER || "").trim().toLowerCase();
const scale = process.env.SCALE || "2";

if (!token || !fileKey) {
  throw new Error("Missing FIGMA_TOKEN or FILE_KEY");
}

const raw = JSON.parse(fs.readFileSync(process.env.FIGMA_FILE, "utf8"));

const slug = (s) =>
  s.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-+|-+$/g, "").slice(0, 80) || "frame";

const frames = [];

function collect(page, node) {
  if (node.type === "SECTION") {
    for (const child of node.children || []) collect(page, child);
    return;
  }
  if (node.type === "FRAME" && !(fileKey === designFileKey && retiredFrames.has(node.id))) {
    frames.push({ page: page.name, node });
  }
}

for (const page of raw.document.children || []) {
  if (pageFilter && !page.name.toLowerCase().includes(pageFilter)) continue;
  for (const node of page.children || []) collect(page, node);
}

fs.mkdirSync("design/figma/screens", { recursive: true });
fs.mkdirSync("design/screens", { recursive: true });

const manifest = [];
const used = new Set();

for (const { page, node } of frames) {
  let name = slug(`${page}-${node.name}`);
  let base = name;
  let i = 2;
  while (used.has(name)) name = `${base}-${i++}`;
  used.add(name);

  fs.writeFileSync(
    `design/figma/screens/${name}.json`,
    JSON.stringify(node, null, 2)
  );

  manifest.push({
    id: node.id,
    name: node.name,
    page,
    slug: name,
    json: `design/figma/screens/${name}.json`,
    image: `design/screens/${name}.png`,
    width: node.absoluteBoundingBox?.width,
    height: node.absoluteBoundingBox?.height,
  });
}

writeIndex({ file: raw.name, lastModified: raw.lastModified, styles: raw.styles || {}, screens: manifest });

const BATCH = 30;
for (let i = 0; i < manifest.length; i += BATCH) {
  const batch = manifest.slice(i, i + BATCH);
  const ids = batch.map((m) => m.id).join(",");
  const res = await fetch(
    `https://api.figma.com/v1/images/${fileKey}?ids=${ids}&format=png&scale=${scale}`,
    { headers: { "X-Figma-Token": token } }
  );
  if (!res.ok) throw new Error(`Figma images ${res.status}: ${await res.text()}`);
  const data = await res.json();

  for (const m of batch) {
    const url = data.images?.[m.id];
    if (!url) continue;
    const img = await fetch(url);
    if (!img.ok) continue;
    fs.writeFileSync(m.image, Buffer.from(await img.arrayBuffer()));
  }
}

console.log(`Exported ${manifest.length} frames`);
