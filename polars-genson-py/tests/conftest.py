"""Configuration for pytest tests: every test's rows are read by both typed routes.

Typed output reads its rows once where it can, and otherwise infers their schema and then
decodes them. Both must give the same output, so a test that passes says nothing of which
it tested. Here:

- each call for typed output is made by both, and the outputs compared: schema, values,
  order, metadata and errors;
- the rows given to any call that infers or normalises (typed or not) are decoded by both,
  repeated until there are enough for reading once to look for maps in them, and the exact
  Avro schema and the values compared;
- the route the repeated rows took is recorded, and a test whose rows were not all read once
  fails unless ``both_routes.FALLBACKS`` names it with the routes it takes;
- so is the route of the typed output a test itself asks for, to a column or to Parquet.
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
    """Read this test's rows by both routes, and check the routes against those named."""
    routes = both_routes.install(monkeypatch)
    yield
    both_routes.check(request.node, routes)
