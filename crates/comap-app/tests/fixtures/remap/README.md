# Remap examples

Examples for `remap()` in `crates/comap-app/src/mapping/remap.rs`: the mapping
`m1.json` remapped to the server's mapping `m2.json` gives `m3.json` with
the changes of `case.toml`, or fails with its `error` and has no `m3.json`.
With `migration = true`, the remap is that of the migration (`migrate()`).
The `description` of `case.toml` is the difference of `m3` to `m1`. The test
`fixtures` in `remap.rs` checks all examples.

```sh
comap mappings remap --m1 <case>/m1.json --m2 <case>/m2.json > <case>/m3.json
```

The changes and errors are printed to stderr. All examples use `ICD10CM` with
concept `C0000001` ("Concept one").
Versions `2023` and `2024` are from the UMLS releases `2023AA` and `2024AA`,
`2025` from `2025AA`.
