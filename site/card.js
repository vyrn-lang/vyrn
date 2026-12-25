// The whirlpool of the landing page, drawn once per card. The card's own name seeds it, so a rebuild draws the same water.
const seeded = (text) => {
  let h = 2166136261;
  for (const c of text) h = Math.imul(h ^ c.codePointAt(0), 16777619);
  return () => {
    h = Math.imul(h ^ (h >>> 15), 2246822507);
    h = Math.imul(h ^ (h >>> 13), 3266489909);
    return ((h ^= h >>> 16) >>> 0) / 4294967296;
  };
};

function water(canvas, random) {
  const g = canvas.getContext("2d");
  const { width: w, height: h } = canvas;
  g.save();
  g.translate(w * 0.8, h * 0.5);
  g.rotate(-0.1);
  const ring = w * 0.46;
  const flat = 0.5;
  for (let i = 0; i < 16000; i += 1) {
    const r = ring * (0.15 + 1.2 * random());
    const a = random() * Math.PI * 2;
    const near = Math.exp(-(((r - ring) / (ring * 0.16)) ** 2));
    const hue = random() < 0.14 ? 65 : 245 + 60 * random();
    g.fillStyle = `oklch(${0.55 + 0.35 * near} ${0.05 + 0.09 * random()} ${hue} / ${(0.4 + 0.9 * near) * random()})`;
    const size = 1 + 1.8 * random();
    g.fillRect(Math.cos(a) * r, Math.sin(a) * r * flat, size, size);
  }
  for (const [blur, width, alpha] of [[70, 8, 0.4], [24, 3, 1]]) {
    g.shadowColor = `oklch(0.7 0.16 285 / ${alpha})`;
    g.shadowBlur = blur;
    g.lineWidth = width;
    g.strokeStyle = `oklch(0.92 0.06 60 / ${alpha})`;
    g.beginPath();
    g.ellipse(0, 0, ring, ring * flat, 0, 0, Math.PI * 2);
    g.stroke();
  }
  g.restore();
  // The words sit on still water.
  const calm = g.createLinearGradient(w * 0.4, 0, w * 0.54, 0);
  calm.addColorStop(0, "rgb(0 0 0 / 0.93)");
  calm.addColorStop(1, "transparent");
  g.globalCompositeOperation = "destination-out";
  g.fillStyle = calm;
  g.fillRect(0, 0, w, h);
}

// Shrinks the title until it, the blurb and the frame fit.
function fit(card) {
  const h1 = card.querySelector("h1");
  const say = card.querySelector(".say");
  const room = card.clientHeight - 230;
  for (let size = 104; size > 40 && (say.offsetHeight > room || h1.scrollWidth > h1.clientWidth); size -= 4) h1.style.fontSize = `${size}px`;
}

// Called by `scripts/site-cards.mjs`: leaves card `i` alone on the page, and returns its name, or nothing past the last.
globalThis.show = async (i) => {
  document.querySelector(".shown")?.classList.remove("shown");
  const card = document.querySelectorAll("[data-card]")[i];
  if (!card) return "";
  card.classList.add("shown");
  water(card.querySelector("canvas"), seeded(card.dataset.card));
  // Showing a card can request its font faces, and a title is measured in its own.
  await document.fonts.ready;
  fit(card);
  return card.dataset.card;
};
