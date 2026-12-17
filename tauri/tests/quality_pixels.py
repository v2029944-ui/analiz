"""Compare decoded RGBA, including image size, without installing image libraries."""

import base64
import hashlib
import json

SHOTS = ("totals.png", "dynamics.png", "coincident-lines.png")
COMPARE = """
async ([left, right]) => {
  const [a,b] = await Promise.all([left,right].map(async src => {
    const img = new Image();
    img.src = "data:image/png;base64,"+src;
    await img.decode();
    return img;
  }));
  const canvas = document.createElement("canvas");
  const w = canvas.width = Math.max(a.width,b.width);
  const h = canvas.height = Math.max(a.height,b.height);
  const ctx = canvas.getContext("2d",{willReadFrequently:true});
  function rgba(img) {
    ctx.clearRect(0,0,w,h);
    ctx.drawImage(img,0,0);
    return ctx.getImageData(0,0,w,h).data;
  }
  const x=rgba(a), y=rgba(b), diff=ctx.createImageData(w,h);
  let changed=0;
  for(let i=0;i<x.length;i+=4) {
    const col=(i/4)%w, row=Math.floor(i/(4*w));
    const inA=col<a.width && row<a.height, inB=col<b.width && row<b.height;
    const different=inA!==inB || x[i]!==y[i] || x[i+1]!==y[i+1] ||
      x[i+2]!==y[i+2] || x[i+3]!==y[i+3];
    if(different) changed++;
    diff.data[i]=different?255:y[i];
    diff.data[i+1]=different?0:y[i+1];
    diff.data[i+2]=different?80:y[i+2];
    diff.data[i+3]=different?255:60;
  }
  ctx.putImageData(diff,0,0);
  return {before:[a.width,a.height],after:[b.width,b.height],changed,
    png:canvas.toDataURL('image/png').split(',')[1]};
}
"""


def digest(data):
    return hashlib.sha256(data).hexdigest()


def compare(page, folder, approvals):
    diffs = folder / "diff"
    diffs.mkdir()
    results = {}
    for name in SHOTS:
        pair = [(folder / side / name).read_bytes() for side in ("before", "after")]
        images = [base64.b64encode(data).decode("ascii") for data in pair]
        item = page.evaluate(COMPARE, images)
        (diffs / name).write_bytes(base64.b64decode(item.pop("png")))
        hashes = [digest(data) for data in pair]
        item["hashes"] = hashes
        item["status"] = "same"
        if item["changed"]:
            item["status"] = "approved" if approvals.get(name) == hashes else "review"
        results[name] = item
    (folder / "pixels.json").write_text(json.dumps(results, indent=2), encoding="utf-8")
    return results
