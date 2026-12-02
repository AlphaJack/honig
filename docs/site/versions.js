// The version menu of the book. Each built page loads this one copy from the root of the site with its own version in
// `data-version`; `versions.json` beside it lists every version and its folder.
(() => {
  const script = document.currentScript;
  const current = script.dataset.version;
  const root = new URL('.', script.src);
  fetch(new URL('versions.json', root))
    .then((r) => r.json())
    .then((versions) => {
      const here = versions.find((v) => v.name === current);
      const folder = new URL(here ? here.path : '', root).pathname;
      // The page in the folder of another version: the same file when it has one.
      const page = location.pathname.startsWith(folder) ? location.pathname.slice(folder.length) : '';
      const select = document.createElement('select');
      select.className = 'version-menu';
      select.setAttribute('aria-label', 'Version of the book');
      for (const v of versions) {
        const option = new Option(v.name, v.name, false, v.name === current);
        select.add(option);
      }
      select.onchange = () => {
        const v = versions.find((x) => x.name === select.value);
        const target = new URL(v.path + page, root);
        fetch(target, { method: 'HEAD' })
          .then((r) => { location.href = r.ok ? target : new URL(v.path, root); })
          .catch(() => { location.href = new URL(v.path, root); });
      };
      const buttons = document.querySelector('#mdbook-menu-bar .right-buttons');
      if (buttons) buttons.prepend(select);
    })
    .catch(() => {});
})();
