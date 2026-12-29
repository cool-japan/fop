# fop-context

[![Crates.io](https://img.shields.io/crates/v/fop-context.svg)](https://crates.io/crates/fop-context)
[![Documentation](https://docs.rs/fop-context/badge.svg)](https://docs.rs/fop-context)
[![License](https://img.shields.io/crates/l/fop-context.svg)](LICENSE)

The context of one job: limits, cancellation, a deadline, and events for the
caller.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** The
programming interface can still change. Layout, renderers, the `fop` command and the
bindings use this crate for every job.
What does not work yet is in [LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Contents

| Type | Purpose |
|---|---|
| `Context`, `ContextBuilder` | shared by all steps of a job; cheap to clone, `Send + Sync` |
| `Limits` | pages, areas, image pixels and other amounts; `Limits::strict()` for services |
| `CancelToken` | stops a job from another thread |
| `Clock` | the time for the deadline; needed on `wasm32-unknown-unknown` only |
| `Event`, `Severity`, `EventPolicy` | messages about the document, and which of them stop the job |
| `EventSink`, `LogSink`, `CollectSink`, `TeeSink` | receivers of events |
| `apache_key` | the key of the same event in Apache FOP |

```rust
use fop_context::{CancelToken, Context, Limits, StopReason};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = CancelToken::default();
    let context = Context::builder()
        .limits(Limits::strict().with_max_pages(Some(100)))
        .cancel_token(token.clone())
        .deadline(Duration::from_secs(30))
        .build()?;
    assert_eq!(context.checkpoint(), Ok(()));

    // Usually from another thread
    token.cancel();
    assert_eq!(context.checkpoint(), Err(StopReason::Cancelled));
    Ok(())
}
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
