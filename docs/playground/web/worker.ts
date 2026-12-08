// Runs the generator off the page's thread, so the page stays responsive during a long run.
import init, { generate } from "../pkg/honig_playground.js";
import wasm from "../pkg/honig_playground_bg.wasm?url";
import { exhausted } from "./memory.ts";

const ready = init({ module_or_path: wasm });

self.onmessage = async ({ data }: MessageEvent<{ files: string }>) => {
  const t0 = performance.now();
  try {
    await ready;
    self.postMessage({ out: generate(data.files), ms: performance.now() - t0 });
  } catch (e) {
    self.postMessage({
      failed: e instanceof Error ? e.message : String(e),
      exhausted: exhausted((await ready).memory),
      ms: performance.now() - t0,
    });
  }
};
