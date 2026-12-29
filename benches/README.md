# Benchmarks

Measurements of the crates with [Criterion](https://bheisler.github.io/criterion.rs/book/),
for finding out whether a change made something slower. They are not a comparison
with Apache FOP, and no such comparison exists. The documents are generated. The
pages are written while the document is laid out, so the time of an output has that
of the layout in it.

| Target | Measures |
|---|---|
| `performance_benchmarks` | parsing, layout, PDF and SVG output and encryption, for several sizes; the group `memory` measures the time of building the data structures, not memory; the group `flow` measures the layout engine for documents of two sizes, whose times per element should be equal |
| `fop_benchmarks` | parsing, layout, output and the computation of styles |
| `comparison_benchmarks` | the steps of a conversion for documents of several sizes |
| `parsing` | parsing only |

```bash
cargo bench --bench performance_benchmarks
cargo bench --bench performance_benchmarks -- "layout/tables"     # one group
cargo bench --bench parsing -- --save-baseline before             # then change something
cargo bench --bench parsing -- --baseline before
```

Close other programs first, and compare only results from the same machine. If
you publish a figure, say which machine, version, command and document it is for.
