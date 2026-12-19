"""Optional batch adapter. No native dependency in the default dashboard."""
import logging
import os
from datetime import date

from collector.changes import ref_close

log = logging.getLogger(__name__)


def _native(closes, asof, horizons):
    from radar import _radar_engine as native

    if native.API_VERSION != 1:
        raise RuntimeError("unsupported engine API")
    day = asof.toordinal()
    limits = {"1d": day - 1, "1w": day - 7, "1m": day - 30, "1y": day - 365,
              "ytd": date(asof.year - 1, 12, 31).toordinal()}
    return native.reference_closes([(d.toordinal(), p) for d, p in closes.items()],
                                   [limits[h] for h in horizons])


def quote_references(closes, asof, horizons):
    mode = os.getenv("GOLD_QUOTE_ENGINE", "python")
    if mode in ("shadow", "rust"):
        try:
            result = _native(closes, asof, horizons)
            if len(result) != len(horizons):
                raise ValueError("incomplete native result")
        except (ImportError, AttributeError, RuntimeError, ValueError, TypeError, OverflowError, OSError):
            log.warning("Native quote references unavailable, using Python", exc_info=True)
        else:
            if mode == "rust":
                return result
            expected = [ref_close(closes, asof, h) for h in horizons]
            if result != expected:
                log.warning("Native quote references differ, returning Python results")
            return expected
    return [ref_close(closes, asof, h) for h in horizons]
