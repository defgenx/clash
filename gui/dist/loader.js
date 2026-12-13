// What a view shows while it reads its data: a spinner and a line saying what
// it reads, with placeholder cards under it when the view is a list. Styled
// `.loader` in style.css.
(function () {
  const escape = (text) => String(text).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

  function loaderMarkup(label, { rows = 0, inline = false } = {}) {
    const skel = rows > 0 ? `<div class="loader-skel">${"<span></span>".repeat(Math.min(rows, 8))}</div>` : "";
    return (
      `<div class="loader${inline ? " inline" : ""}" role="status" aria-live="polite">` +
      `<span class="loader-orb"></span><span class="loader-label">${escape(label)}</span>${skel}</div>`
    );
  }

  const api = { loaderMarkup };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
