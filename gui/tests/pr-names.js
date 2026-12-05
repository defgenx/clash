// Fixtures only: the `prNames` the backend sends with an item
// (`application::workflow::pr_names`): each PR's `repo` and `label`, by URL.
function prNames(meta) {
  const out = {};
  for (const pr of [meta && meta.pr, ...((meta && meta.linkedPrs) || [])]) {
    const m = /^https?:\/\/[^/]+\/([^/]+)\/([^/]+)\/pull\/(\d+)/.exec((pr && pr.url) || "");
    if (m) out[pr.url] = { repo: `${m[1]}/${m[2]}`, label: `${m[2]}#${m[3]}` };
  }
  return out;
}

/// `item` with the names the backend would have sent.
const named = (item) => ({ ...item, prNames: prNames(item.meta) });

module.exports = { prNames, named };
