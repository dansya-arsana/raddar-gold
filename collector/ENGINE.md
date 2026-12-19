# Optional quote reference engine

The dashboard defaults to Python and has no extra build requirement.
GOLD_QUOTE_ENGINE=shadow compares the optional radar._radar_engine API version 1
against the Python reference closes, logs disagreements and returns Python.
GOLD_QUOTE_ENGINE=rust selects the native result. Both modes fall back to Python
on a missing extension or invalid data. Unset the variable to disable the adapter.
Only historical closes used by dashboard quote rows are affected.
No live price fetches or display rounding move into Rust.

For integration testing, make the matching extension importable in the collector
environment and run TEST_NATIVE_QUOTES=1 with pytest. The optional parity test
fails if the native module cannot actually load.
