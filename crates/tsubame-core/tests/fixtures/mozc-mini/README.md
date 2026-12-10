# mozc-mini

A tiny dictionary in the layout of Mozc's `src/data/dictionary_oss`, used by
the integration tests. The words, classes and costs were written by hand for
tsubame; nothing here is copied from Mozc's data.

* `dictionary*.txt`: `reading<TAB>left id<TAB>right id<TAB>cost<TAB>surface`
* `connection_single_column.txt`: the class count, then one cost per line; the
  cost of a word with left id `l` following a word with right id `r` is at
  line `r * count + l` (counting from zero after the first line)
* `id.def`: `id<SPACE>class name`
