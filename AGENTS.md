# Gana project instructions

Read `docs/v1-scope.md`, `docs/architecture.md`, `docs/roadmap.md` and `docs/editor-design.md` before making changes. The version-one scope defines release requirements and acceptance gates. The architecture is the project baseline. Keep the full scope visible while working on individual milestones.

## Direction

- Build an open-source, Rust-first engine for realistic, large open worlds.
- Keep the editor and exported runtime separate. Gameplay must work without the editor.
- Deliver visual scripting and visual authoring tools so creators can build games without writing code.
- Keep the editor minimal and spacious, with black backgrounds, white text and no gradients. Keep scene content in its natural colors.
- Measure CPU, GPU, memory and loading costs throughout development.

## Working on the project

- Select work against the version-one scope and follow the milestone order in the roadmap. Link substantial work to its V1 requirement IDs and record evidence. Build a small working result at each stage and keep later systems on the roadmap.
- Keep the V1 scope, release gates, checklist routing, roadmap, relevant documentation and generated dashboard synchronized. Follow docs/progress-workflows.md and run both generator checks. Verify release gates only with evidence for every declared target.
- Preserve the architecture's module boundaries. Add dependencies only when a current feature needs them.
- Evaluate upstream code for licensing, platform support and integration cost. Keep required notices and record upstream versions. Port or integrate components where appropriate.
- Treat upstream implementations as a starting point. Look for improvements to performance, memory use, usability and maintainability in Gana's own context. Test promising ideas against a baseline before adopting them. Record results and keep useful upstream fixes in view.
- Do not mark a feature complete until its behavior is implemented, tested and documented. Report blockers and incomplete work plainly.
- Run formatting, Clippy and workspace tests for Rust changes. Add tests for behavior changes and benchmarks for performance-sensitive work.
- Update the README, roadmap and relevant design notes as behavior changes. Keep descriptions accurate about what works today.
- Keep the README sections "Why Gana?" and "What makes it special?" stable unless the project direction changes or the user requests an edit. Keep "Performance" to one short paragraph and replace its contents only for substantial measured improvements or genuinely unique results. Keep "Where we are headed" to at most one paragraph and replace its contents only at major milestones or when priorities change. Never append routine updates to either section. Keep detailed measurements and history in the documentation. Label synthetic benchmarks with their conditions and distinguish planned work from shipped features.
- Use a single hyphen for prose separators. Preserve required command flags and code syntax.
- Present the README's "What makes it special?" section as one sentence per line, without bullets or blank lines between sentences. Use HTML line breaks to keep the spacing compact on GitHub.
- Work in the local project checkout. Keep commits focused and publish updates to the connected Gana repository when access permits. Verify the remote result.
- Record significant architecture changes and their reasons in `docs/architecture.md`. If evidence requires a change, explain its impact and preserve the project goals.
