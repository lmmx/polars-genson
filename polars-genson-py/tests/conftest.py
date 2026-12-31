"""Configuration for pytest tests: every test's rows are read both ways.

By default rows are inferred in place and streamed into columns. Rows and options that does not
cover are inferred one by one and decoded by way of tokens, as all were before. Both must give
the same output, so a test that passes says nothing of which it tested. Here:

- each call for typed output is made both ways, and the outputs compared: files byte for byte,
  metadata included, or the columns' types and values, and errors;
- the rows given to any call that infers or normalises (typed or not) are decoded both ways,
  repeated until there are enough to be inferred in place, and the exact Avro schema and the
  values compared;
- how the rows were read is recorded, and a test whose rows were not all inferred in place and
  streamed fails unless ``both_routes.FALLBACKS`` names it with what else they take.
"""

import both_routes
import polars as pl
from pytest import fixture

# Configure Polars for tests
cfg = pl.Config()
cfg.set_tbl_cols(-1)
cfg.set_tbl_rows(-1)


@fixture(autouse=True)
def _both_routes(request, monkeypatch):
    """Read this test's rows both ways, and check how they were read."""
    routes = both_routes.install(monkeypatch)
    yield
    both_routes.check(request.node, routes)
