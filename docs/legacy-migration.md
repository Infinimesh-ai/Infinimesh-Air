# EnvPilot prototype migration

The previous EnvPilot prototype had a different product boundary: cross-platform
templates could install packages, configure Git/SSH, and deliver encrypted API
keys to a remote Agent. That model is not the Infinimesh Air design.

During migration:

- `.envpilot-data/` and `.envpilot-agent.json` remain ignored legacy runtime data.
  Air never reads or imports them automatically.
- Provider credentials stay with official applications/CLIs or CC Switch. Air only
  observes safe metadata such as version, process state, permissions, modification
  time, and file size.
- macOS/Windows executors, arbitrary environment-secret templates, model endpoint
  tests, and server-delivered credentials are legacy-only behavior and are not part
  of Air.
- The old source remains available temporarily as implementation reference until
  equivalent Air contracts are covered by tests. It must not be deployed as an Air
  service.

Removing legacy runtime data is an explicit manual operation because it may contain
test keys, database state, or audit history. The Air migration never deletes it as
a side effect.
