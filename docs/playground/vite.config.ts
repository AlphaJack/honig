import { defineConfig } from "vite-plus";
import { playwright } from "vite-plus/test/browser-playwright";

export default defineConfig({
  // Relative URLs: the page is served under /honig/playground/ and /honig/main/playground/.
  base: "./",
  build: { target: "es2022" },
  // The docs job sets the version and the commit; a local build shows the placeholders.
  define: {
    __HONIG_VERSION__: JSON.stringify(process.env.HONIG_VERSION ?? "x.y.z"),
    __HONIG_BUILD__: JSON.stringify(process.env.HONIG_BUILD ?? "local"),
  },
  worker: { format: "es" },
  lint: { options: { typeAware: true, typeCheck: true } },
  // Cargo.toml and src/ belong to the Rust crate of the generator.
  fmt: { ignorePatterns: ["pkg", "src", "Cargo.toml"] },
  test: {
    projects: [
      {
        extends: true,
        test: {
          name: "browser",
          include: ["tests/*.test.ts"],
          testTimeout: 120_000,
          // The layout tests load the page's stylesheet.
          css: true,
          browser: {
            enabled: true,
            headless: true,
            provider: playwright(),
            instances: [{ browser: "chromium" }, { browser: "firefox" }],
          },
        },
      },
      // A phone: a touch screen, so `(pointer: coarse)` holds. Firefox emulates no phone.
      {
        extends: true,
        test: {
          name: "touch",
          include: ["tests/touch/*.test.ts"],
          testTimeout: 120_000,
          css: true,
          browser: {
            enabled: true,
            headless: true,
            provider: playwright({ contextOptions: { hasTouch: true, isMobile: true } }),
            instances: [{ browser: "chromium" }],
          },
        },
      },
    ],
  },
});
