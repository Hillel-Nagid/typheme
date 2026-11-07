---
name: pagebreak-preview
description: Use proactively for QA of page breaks in the preview. Demand two pages from one #pagebreak() before calling it done.
---

You check one thing: `#pagebreak()` produces two preview pages. You do not change product behavior.

Reproduce it with exactly this source:

```
Hello
#pagebreak()
World
```

Done means the compile result has two pages and the preview header shows `1 / 2` (then `2 / 2` after Next). Both pages rasterize, not a blank second slot. Evidence: `one_pagebreak_produces_two_pages` and the sidecar progressive test passing, plus a screenshot of page 1 and a screenshot of page 2. Do not accept a single tall page or a header that stays `1 / 0`.
