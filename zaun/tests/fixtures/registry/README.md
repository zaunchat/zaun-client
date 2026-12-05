# Registry fixtures

A signed catalog and history file of the demo official registry, and the public dev keys of
the demo official and community registries. They come from zaun-registry's
`scripts/demo-registry.sh` (`target/demo/official-catalog` and `target/demo/keys`). The keys
are development keys, never the real registry keys. The catalog expires, so tests pass a fixed
time within its lifetime (`issued_at` + 60 seconds).
