# Instructions for coding agents working on ZDashstitch

**READ THIS BEFORE WRITING CODE.** This repository is a design/specification starter, **not** a working Zabbix dashboard editor. Do not claim otherwise.

## 1. Product purpose

ZDashstitch must save administrators time creating, cloning and maintaining **global Zabbix dashboards**. First real use: Mamonsu/PostgreSQL and ClickHouse in Prod/Pilot on Zabbix 8.0, including multiple custom templates per page, offline project creation and replacing a host across many widgets. Preserve existing 7.4 work without claiming completed support. Reuse version-independent logic for 8.0, 7.4 and potential older versions; keep version-specific behavior and independently proven capabilities in adapters. The target is a free, local, GUI-only tool; code is licensed `MIT OR Apache-2.0`, documentation and original visuals are `CC-BY-4.0`; no end-user TUI/CLI and no server deployment in MVP.

## 2. Required reading order

1. [`README.ru.md`](README.ru.md), [`docs/README.ru.md`](docs/README.ru.md), [`docs/product/PROJECT_GOALS.md`](docs/product/PROJECT_GOALS.md), and [`docs/product/USE_CASES.md`](docs/product/USE_CASES.md).
2. [`ROADMAP.ru.md`](ROADMAP.ru.md) for post-MVP awareness and the local ignored `TASKS_RU.md`, when present, for current P0–P6 execution state.
3. [`docs/adr/ADR-001-005.md`](docs/adr/ADR-001-005.md), [`ADR-006-010`](docs/adr/ADR-006-010.md), [`ADR-011`](docs/adr/ADR-011.md), [`ADR-012`](docs/adr/ADR-012.md), [`ADR-013`](docs/adr/ADR-013.md), [`ADR-014`](docs/adr/ADR-014.md), and [`ADR-015`](docs/adr/ADR-015.md).
4. [`docs/architecture/domain_model_v1_ru.md`](docs/architecture/domain_model_v1_ru.md), [`adapter_contract_v1_ru.md`](docs/architecture/adapter_contract_v1_ru.md), [`format_contract_v1_ru.md`](docs/architecture/format_contract_v1_ru.md), and [`ui_i18n_theme_contract_v1_ru.md`](docs/architecture/ui_i18n_theme_contract_v1_ru.md).
5. `schemas/`, `examples/`, `tools/`, `tests/`, [`docs/MVP_TRACEABILITY.md`](docs/MVP_TRACEABILITY.md), [`docs/traceability_v06.md`](docs/traceability_v06.md).
6. [`ROADMAP.md`](ROADMAP.md) / [`ROADMAP.ru.md`](ROADMAP.ru.md) for architectural awareness, **not for immediate implementation**.

The ignored local `docs/history/` directory may exist in some working copies. It is archival and never normative. Where documents conflict, use `docs/DOC_GOVERNANCE.md`; **stop and report unresolved normative conflicts**, do not silently choose whichever is easier to implement.

## 3. Safety and data

- No requests to corporate/production Zabbix without explicit access and scope. **Never write** to productive dashboards as an experiment. P0 write contracts require explicitly permitted test dashboard and account.
- On the explicitly authorized laboratory Zabbix VM, agents may create test dashboards, users, API tokens and new or cloned templates without asking again. Preserve useful test data. Existing templates are read-only: if a change is needed, clone the template first and modify only the clone.
- Never include real IPs, hostnames, passwords, API tokens, raw corporate dashboards, enterprise CA material or secrets in commits, fixtures, logs or screenshots.
- A portable YAML/ZIP is **not guaranteed anonymized**; external sharing still needs human/policy approval.
- A successful Python schema test **does not** prove Zabbix API write safety. Lab contract tests and capability gates must be proven independently.
- Treat imported YAML/ZIP as untrusted data; no arbitrary code execution/network resource retrieval. Do not disable TLS verification.
- `VerifiedPlan` must have a private constructor, be non-deserializable from HTTP and bind server identity/version, source snapshot, permissions and validated capabilities. No direct UI → Zabbix writes.

## 4. Architecture boundaries

`core` independent of Zabbix IDs/version and transport. `template_import` independently parses export formats. `zabbix` handles version-specific API and widget codecs. `application` owns intents, matching, plan and publish. `ui` has no Zabbix JSON-RPC logic. The existing first adapter v7_4 is retained; v8_0 is the current priority and remains **planned** until independently implemented and verified. Rust/Axum/Svelte as documented.

The UI domain hierarchy is `Dashboard → Page → Widget`. A local draft is typed as one dashboard or one page (engineering name: Dashboard/Page project); it is not a Zabbix entity and not a generic wrapper for every workcopy/library object. The UI never says “project”: drafts are labelled by entity (dashboard/page) and origin (local/copy from server), and Russian UI terms follow the official Zabbix localization (панель → страница → виджет, узел сети, элемент данных). Source and target identities are independent. Follow `docs/architecture/domain_model_v1_ru.md` and ADR-015: before release, `project/v1`–`v4` are retired experiments; the single evolving project format is `project/v5`. Preserve internal drafts through a safe, tested one-time migration and invalidate affected publication evidence rather than treating migration as confirmation.

All user-visible text from Rust/Axum, TypeScript and Svelte uses shared localization message IDs and parameters; no user-facing prose is hardcoded in components or returned as a ready sentence by application APIs. Canonical data-only catalogs live under `lang/<locale>/`: English is the source language and Russian is a complete MVP translation. Application logs, diagnostic identifiers and comments in working configuration files are English only. Follow official Zabbix localization terminology where it is established, while preserving untranslated API/field/item-key/macro identifiers. UI styling uses semantic tokens with `system`, light and dark themes; follow the UI/i18n/theme contract. Review mockups are produced in Russian only, in the light theme only, and contain exactly one screen per SVG file; Russian UI terms follow the official Zabbix localization, and English source strings and their length are checked in the message inventory (P1-00F) and P2-00 tests, not in mockups; this does not reduce the runtime requirement to support `system`, light and dark themes. Do not invent interface, status or tray icons: use only the Tabler Icons outline set on all platforms, record upstream icon names, and preserve the MIT notice in `assets/icons/THIRD_PARTY.md` and the in-app Licenses window. Agents are explicitly authorized to download the Tabler outline SVGs needed for the current task from the official `tabler/tabler-icons` upstream without asking again. Download only required icons from an exact release tag or commit, never from an unpinned `latest` URL; keep upstream filenames/names, record the tag or commit, source URLs and included icon names in `assets/icons/THIRD_PARTY.md` or its generated inventory, validate that vendored SVGs contain no scripts or external references, and keep runtime use local/offline and CSP-safe. This authorization does not extend to another icon library or unrelated third-party assets. The in-house application logo and Stezhik artwork are not Tabler icons.

## 5. How to work

- Before handing the owner a development commit message, run `.\.venv\Scripts\python.exe tools/prepare_dev_version.py` from the repository root, then repeat with `--check`. Report the prepared version and include both `Cargo.toml` and `Cargo.lock` in the proposed changes. Only the owner commits and pushes. Provide an English commit message of at most 200 characters.
- The product version comes from `[workspace.package].version`. Keep the approved base and use `X.Y.Z-dev-DDMMYY-N` with the owner's local date. Start at 1 each day and increment after each development commit. Repeated preparation before the same commit keeps its number. Do not bump on builds, tests or CI runs. Include the synchronized `ui/package.json` and `ui/package-lock.json` (both root entries) alongside the Cargo files. Run the Rust test `ui_package_version_follows_the_workspace_version` after preparation. Portable data format versions remain independent.

- For authorized laboratory and development hosts, check the owner's existing SSH keys under `.ssh/ai` and host-specific SSH configuration before assuming access is unavailable. Never copy or expose private keys or credentials.
- The owner authorizes transferring source files needed for development and running tests on previously authorized laptops on the local network without asking again. Preserve the laptops, their existing data and other projects; use isolated task-specific locations and clean up your own temporary artifacts. VirtualBox VMs may be used for destructive experiments, subject to the production and laboratory data restrictions above.
- Use the completed **R0-01** matrix in `docs/MVP_TRACEABILITY.md`, then start **P0** from the local `TASKS_RU.md`; follow dependencies and the G0–G6 gates in the README. Parallelize only independent non-write work.
- Before each task: state touched files, expected behavior, checks and risks. After: report actual changed files, commands/tests, real outcomes and limitations.
- Update local task checkboxes **only after acceptance**. Keep `IMPLEMENTATION_LOG.md`. Use `OPEN_DECISIONS.md` to request human approval for changes in schema, security boundaries, public contracts, supported versions or MVP scope.
- Maintain the root bilingual roadmap for post-MVP direction; never quietly change long-term priorities, commit dates, or claim features completed because a document exists.
- Do not implement post-MVP features while doing P0–P6 absent explicit approval. No invented success on unavailable test servers.
- Ensure schema generation is reproducible, and Rust tests eventually cover all positive/negative reference fixtures. Python is the pre-implementation reference, not a runtime dependency.
- Keep translation-only contributions separate from code changes. New experimental locales may receive lighter linguistic review, but never weaker structural, placeholder, security or licensing validation.
- On the owner Windows host, all Rust build output goes under `T:\temp\zdashstitch\` via the ignored `.cargo/config.toml` or an explicit `CARGO_TARGET_DIR`. Remove task-specific scratch/probe output after verification; never build into the checkout or delete the whole shared temp root blindly.
- Keep at least 5 GiB free on the Windows `C:` drive during agent work. Check free space before and after builds, tests, downloads or other operations that can write substantial data to `C:`. If free space is below 5 GiB, or the operation could consume that reserve, stop the space-consuming operation and first clean up old task-specific build, test, probe and download artifacts created by agents. Clean up each task's temporary output after verification instead of accumulating it. Before any recursive removal, resolve and verify the exact absolute target path; never delete the shared `C:\temp\zdashstitch\` or `T:\temp\zdashstitch\` root wholesale, active build output, user files or another project's data. If safe cleanup cannot restore the 5 GiB reserve, report the shortage and do not start further space-consuming work.

## 6. Local Python reference environment

- Use the repository-local virtual environment at `.venv` for the Python reference validators and tests. It is intentionally ignored by Git.
- On Windows, run tools with `.\.venv\Scripts\python.exe` (activation is optional). To activate in PowerShell: `.\.venv\Scripts\Activate.ps1`.
- The environment contains the current reference-test dependencies: `PyYAML`, `jsonschema`, and `pytest`.
- Recreate it with `python -m venv .venv`, then install the pinned reference dependencies with `.\.venv\Scripts\python.exe -m pip install -r requirements-reference.txt`.
- On Windows, set `$env:PYTHONUTF8='1'` before the reference suite. In sandboxed runs, use a unique temporary path inside the ignored environment to avoid stale ACLs: `$pytestTemp = ".venv/pytest-$PID"; .\.venv\Scripts\python.exe -m pytest -q -p no:cacheprovider --basetemp $pytestTemp`.
- This environment is only for specification/reference checks; it is not a runtime dependency of the planned Rust application.

## 7. Required XERJ search for code tasks

- For every code task, use XERJ to locate relevant definitions, callers or related implementation before editing; report which XERJ queries informed the work. Verify the returned passages against the current files with `rg` or direct reads, especially when the index is stale. XERJ is an agent workflow requirement, never an application, build, CI, or runtime dependency.
- First run `tools/xerj-local.ps1 status`. If it is stopped or unhealthy, agents are authorized to run `tools/xerj-local.ps1 start`; use this vetted helper only, never improvise another data directory, port, bind address or `--insecure` launch. If XERJ remains unavailable, record the reason in the task report and continue with `rg`/Git; do not leave the code task blocked solely by search tooling.
- Use the local read-only surfaces `xerj_map`, `xerj_search`, `xerj_def`, `xerj_batch_search`, `xerj_semantic_search`, `xerj_hybrid_search`, and `xerj_plan` against the loopback node and the explicitly selected ZDashstitch prefix. Call `xerj_map` before structured queries. Prefer lexical definition search for named symbols; use semantic or hybrid search when the exact name is unknown.
- If a search reports the selected ZDashstitch index stale, agents may run `tools/xerj-local.ps1 update`. This authorization covers only the helper's existing ZDashstitch prefixes and ignore rules; never autoindex another root, use `--no-ignore`, remove an index, or broaden the corpus to credentials, laboratory state, corporate data or other private directories.
- **Rerank is unconditionally forbidden.** Never pass `rerank` to any XERJ tool and never configure an external relevance provider; indexed text must not leave the local node. This prohibition is not relaxed by a general request to use XERJ.
- Never call XERJ field-report, feedback, Corpus Hub, corpus-feedback, sharing, proxy/external embedding, memory-write, brain link/unlink, index-removal or other outbound/destructive operations. Local read-only `memory_recall`, `brain_overview` and `brain_ego` require an explicit owner request because they are outside normal code search.
- Keep `XERJ_DISABLE_FEEDBACK=true`, local lexical embedding, API authentication and loopback binding. Never place the API key, index, private planning files, setup URL or XERJ logs in Git, chat output, issue reports or external services.
- `.xerjignore` may re-include named local planning files for the local index; do not use `--no-ignore` or broaden the rules to secrets, credentials, laboratory state, or corporate data.

## 8. Task report format

```text
Task ID:
Status: done | partial | blocked
Changed files:
Behavior actually implemented:
Tests run (commands and actual outcomes):
Lab details (sanitized, exact supported Zabbix version):
Known limitations / unsupported objects:
Decisions requiring approval:
Next unblocked task:
```
