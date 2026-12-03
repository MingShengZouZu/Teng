import { $, state } from "./state.js";

let smoothWaveAmp = 0.0;
let wavePhase = 0.0;

export function startInkWaveLoop() {
  const canvas = $("inkWaveCanvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");

  function draw() {
    const rect = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.floor(rect.width * dpr));
    const h = Math.max(1, Math.floor(rect.height * dpr));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }

    // Smooth spring interpolation
    const goal = state.isRecording ? Math.max(0.05, state.targetWaveAmp) : 0.0;
    smoothWaveAmp += (goal - smoothWaveAmp) * (goal > smoothWaveAmp ? 0.28 : 0.12);
    wavePhase += state.isRecording ? 0.095 + smoothWaveAmp * 0.14 : 0.025;

    ctx.clearRect(0, 0, w, h);
    const midY = h / 2;
    const maxAmp = h * 0.42;

    // Subtle tranquil horizon hair-line
    ctx.beginPath();
    ctx.moveTo(0, midY);
    ctx.lineTo(w, midY);
    ctx.strokeStyle = "rgba(216, 198, 165, 0.11)";
    ctx.lineWidth = Math.max(1, dpr * 0.8);
    ctx.stroke();

    // Multi-layer ink-wash waves (back shadow ribbon + primary gold/cinnabar brushstroke)
    const layers = [
      {
        freq: 2.2,
        speed: 0.72,
        ampScale: 0.65,
        width: 2.0 * dpr,
        color: state.isRecording
          ? `rgba(107, 163, 134, ${(0.22 + smoothWaveAmp * 0.35).toFixed(2)})`
          : "rgba(216, 198, 165, 0.12)",
      },
      {
        freq: 3.4,
        speed: 1.0,
        ampScale: 1.0,
        width: 1.65 * dpr,
        color: null, // gradient
      },
    ];

    layers.forEach((layer) => {
      ctx.beginPath();
      const steps = 72;
      for (let i = 0; i <= steps; i++) {
        const t = i / steps;
        const x = t * w;
        // Soft Hann window envelope so edges taper like a calligraphy brush stroke
        const env = Math.sin(Math.PI * t);
        const idleBreath = Math.sin(t * Math.PI * 2 * layer.freq + wavePhase * layer.speed) * (h * 0.07);
        const activeWave =
          (Math.sin(t * Math.PI * 2 * layer.freq + wavePhase * layer.speed) * 0.65 +
            Math.sin(t * Math.PI * 2 * (layer.freq * 1.9) - wavePhase * 1.35) * 0.35) *
          maxAmp *
          smoothWaveAmp *
          layer.ampScale;
        const y = midY + (idleBreath * (1 - Math.min(1, smoothWaveAmp * 2)) + activeWave) * env;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }

      if (layer.color) {
        ctx.strokeStyle = layer.color;
      } else {
        const grad = ctx.createLinearGradient(0, 0, w, 0);
        if (state.isRecording && smoothWaveAmp > 0.68) {
          grad.addColorStop(0, "rgba(107, 163, 134, 0.75)");
          grad.addColorStop(0.5, "rgba(212, 180, 131, 0.95)");
          grad.addColorStop(1, "rgba(207, 70, 63, 0.92)");
        } else if (state.isRecording) {
          grad.addColorStop(0, "rgba(107, 163, 134, 0.7)");
          grad.addColorStop(0.55, "rgba(212, 180, 131, 0.92)");
          grad.addColorStop(1, "rgba(107, 163, 134, 0.7)");
        } else {
          grad.addColorStop(0, "rgba(212, 180, 131, 0.08)");
          grad.addColorStop(0.5, "rgba(212, 180, 131, 0.38)");
          grad.addColorStop(1, "rgba(212, 180, 131, 0.08)");
        }
        ctx.strokeStyle = grad;
      }
      ctx.lineWidth = layer.width;
      ctx.lineCap = "round";
      ctx.stroke();
    });

    requestAnimationFrame(draw);
  }

  requestAnimationFrame(draw);
}

export function triggerDoneStamp() {
  const stamp = $("doneSealStamp");
  if (!stamp) return;
  stamp.classList.remove("stamp-active");
  // Force reflow to replay animation cleanly
  void stamp.offsetWidth;
  stamp.classList.add("stamp-active");
}

