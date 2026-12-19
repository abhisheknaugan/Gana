const search = document.querySelector("#search");
const status = document.querySelector("#status");
const cards = [...document.querySelectorAll(".card")];

function filter() {
  const query = search.value.trim().toLowerCase();
  let visible = 0;
  for (const card of cards) {
    const groupMatches = card.dataset.group.toLowerCase().includes(query);
    let matches = 0;
    const rows = [...card.querySelectorAll("li[data-status]")];
    const cells = [...card.querySelectorAll(".cell")];
    rows.forEach((row, i) => {
      const match = (groupMatches || row.textContent.toLowerCase().includes(query))
        && (status.value === "all" || row.dataset.status === status.value);
      row.hidden = !match;
      cells[i].hidden = !match;
      if (match) matches++;
    });
    card.hidden = matches === 0;
    visible += matches;
  }
  document.querySelector("#empty").hidden = visible !== 0;
}

search.addEventListener("input", filter);
status.addEventListener("change", filter);
document.addEventListener("click", event => {
  const cell = event.target.closest(".cell");
  if (!cell) return;
  const row = document.getElementById(cell.getAttribute("href").slice(1));
  if (!row) return;
  event.preventDefault();
  row.closest("details").open = true;
  history.replaceState(null, "", cell.getAttribute("href"));
  row.focus();
  row.scrollIntoView({ block: "nearest" });
});

if (location.hash) {
  const row = document.getElementById(location.hash.slice(1));
  if (row?.closest("details")) row.closest("details").open = true;
}
