// Runs the generator off the page's thread, so the page stays responsive during a long run. The query of this
// script's URL versions the module, so a browser never pairs a cached module with a newer page.
const version = self.location.search;
const ready = import(`./pkg/honig_playground.js${version}`).then(async (m) => {
  await m.default({ module_or_path: new URL(`./pkg/honig_playground_bg.wasm${version}`, import.meta.url) });
  return m;
});

self.onmessage = async ({ data }) => {
  const t0 = performance.now();
  try {
    const { generate } = await ready;
    self.postMessage({ out: generate(data.files), ms: performance.now() - t0 });
  } catch (e) {
    self.postMessage({ failed: String(e?.message ?? e), ms: performance.now() - t0 });
  }
};
