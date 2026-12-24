const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

function setup() {
  const events = {};
  const search = { value: "", addEventListener() {} };
  const status = { value: "all", addEventListener() {} };
  const empty = { hidden: true };
  const card = { dataset: { group: "Rendering" }, open: false, hidden: false,
    tagName: "DETAILS", parentElement: null };
  const row = { dataset: { status: "done" }, textContent: "Lighting",
    hidden: false, parentElement: card, matches: () => true,
    focus() { this.focused = true; }, scrollIntoView() { this.scrolled = true; } };
  card.querySelectorAll = () => [row];
  const document = {
    querySelector: selector => ({ "#search": search, "#status": status, "#empty": empty })[selector],
    querySelectorAll: () => [card],
    getElementById: id => id === "rendering-0" ? row : null,
    addEventListener: (name, fn) => { events[name] = fn; }
  };
  const window = { addEventListener: (name, fn) => { events[name] = fn; } };
  const location = { hash: "" };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "../site/progress.js"), "utf8"),
    { document, window, location });
  return { events, search, status, empty, card, row, location };
}

test("hash navigation opens and focuses the matching check", () => {
  const state = setup();
  state.search.value = "missing";
  state.status.value = "todo";
  state.location.hash = "#rendering-0";
  state.events.hashchange();
  assert.equal(state.search.value, "");
  assert.equal(state.status.value, "all");
  assert.equal(state.card.open, true);
  assert.equal(state.row.focused, true);
  assert.equal(state.row.scrolled, true);
});

test("map links update the hash and open their check", () => {
  const state = setup();
  let prevented = false;
  state.events.click({ target: { closest: () => ({ getAttribute: () => "#rendering-0" }) },
    preventDefault() { prevented = true; } });
  assert.equal(prevented, true);
  assert.equal(state.location.hash, "#rendering-0");
  assert.equal(state.row.focused, true);
});
