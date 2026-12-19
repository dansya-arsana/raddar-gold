from datetime import date, timedelta
import os
import pytest
from collector import engine

DAY = date(2024, 2, 29)
POINTS = {DAY - timedelta(days=i): float(i) for i in range(500) if i % 5}
H = ("1d", "1w", "1m", "1y", "ytd")


def test_modes(monkeypatch, caplog):
    monkeypatch.delenv("GOLD_QUOTE_ENGINE", raising=False)
    expected = engine.quote_references(POINTS, DAY, H)
    monkeypatch.setattr(engine, "_native", lambda *_: [99.] * len(H))
    monkeypatch.setenv("GOLD_QUOTE_ENGINE", "shadow")
    assert engine.quote_references(POINTS, DAY, H) == expected
    assert "differ" in caplog.text
    monkeypatch.setenv("GOLD_QUOTE_ENGINE", "rust")
    assert engine.quote_references(POINTS, DAY, H) == [99.] * len(H)

    def missing(*_):
        raise ImportError
    monkeypatch.setattr(engine, "_native", missing)
    assert engine.quote_references(POINTS, DAY, H) == expected


@pytest.mark.skipif(not os.getenv("TEST_NATIVE_QUOTES"), reason="optional native extension")
def test_native():
    for delta in range(0, 550, 3):
        asof = DAY - timedelta(days=delta)
        assert engine._native(POINTS, asof, H) == [engine.ref_close(POINTS, asof, h) for h in H]
    assert engine._native({}, DAY, H) == [None] * len(H)
