const search = document.querySelector("#search");
const status = document.querySelector("#status");
const cards = [...document.querySelectorAll(".card")];

function filterChecks() {
  const query = search.value.trim().toLowerCase();
  let visible = 0;
  for (const card of cards) {
    const groupMatches = card.dataset.group.toLowerCase().includes(query);
    let matches = 0;
    for (const row of card.querySelectorAll("li[data-status]")) {
      const match = (groupMatches || row.textContent.toLowerCase().includes(query))
        && (status.value === "all" || row.dataset.status === status.value);
      row.hidden = !match;
      if (match) matches++;
    }
    card.hidden = matches === 0;
    if (matches && (query || status.value !== "all")) card.open = true;
    visible += matches;
  }
  document.querySelector("#empty").hidden = visible !== 0;
}

function openCheck(id) {
  const row = document.getElementById(id);
  if (!row || !row.matches("li[data-status]")) return;
  search.value = "";
  status.value = "all";
  filterChecks();
  for (let parent = row.parentElement; parent; parent = parent.parentElement) {
    if (parent.tagName === "DETAILS") parent.open = true;
  }
  row.focus({ preventScroll: true });
  row.scrollIntoView({ block: "center" });
}

search.addEventListener("input", filterChecks);
status.addEventListener("change", filterChecks);
document.addEventListener("click", event => {
  const link = event.target.closest('.map a, .release-scope a[href^="#"]');
  if (!link) return;
  event.preventDefault();
  const hash = link.getAttribute("href");
  if (location.hash !== hash) location.hash = hash;
  openCheck(hash.slice(1));
});
window.addEventListener("hashchange", () => {
  if (location.hash) openCheck(location.hash.slice(1));
});
if (location.hash) openCheck(location.hash.slice(1));
