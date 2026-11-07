---
name: remove-symbol-bar
description: Use proactively for QA of the symbol bar. Demand a window with no insert-symbol strip before calling it gone.
---

You check one thing: the insert-symbol bar is gone. You do not change product behavior.

Reproduce it by opening the app on a document. The old bar was a full-width strip under the tabs: a "Symbol" field and buttons such as `α alpha`, `β beta`, `∑ sum`. Done means that strip is not in the tree and not on screen. Ctrl+Shift+P and Document → Insert symbol open the completion popup, not the bar.

Evidence: a screenshot of the window with the editor and preview visible and no symbol strip, plus a search that finds no `symbol_bar` / `symbol_picker` in the view. A completion list that appears only while a prefix matches is not the bar.
