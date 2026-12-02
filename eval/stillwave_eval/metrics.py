import numpy as np
from scipy.signal import resample_poly, correlate
from pesq import pesq
from pystoi import stoi
from speechmos import dnsmos

def to16k(x):
    y = resample_poly(np.asarray(x, dtype=np.float64), 1, 3)
    return np.clip(y, -1.0, 1.0).astype(np.float32)  # filter overshoot can exceed full scale; DNSMOS rejects that

def align(ref, test, max_lag=4800):
    """Shift `test` earlier by the lag that maximises cross-correlation with `ref`
    (needed for recordings such as Krisp's, which have unknown latency)."""
    n = min(len(ref), len(test), 48000 * 5)
    c = correlate(test[:n], ref[:n], mode="full", method="fft")
    mid = n - 1
    window = c[mid: mid + max_lag + 1]          # lags 0..max_lag (test delayed)
    lag = int(np.argmax(window))
    out = np.concatenate([test[lag:], np.zeros(lag, dtype=test.dtype)])
    return out[: len(ref)] if len(out) >= len(ref) else np.pad(out, (0, len(ref) - len(out)))

def score(clean48, enhanced48):
    enhanced48 = align(clean48, enhanced48)
    c, e = to16k(clean48), to16k(enhanced48)
    m = min(len(c), len(e))
    c, e = c[:m], e[:m]
    return {
        "dnsmos": float(dnsmos.run(e, 16000)["ovrl_mos"]),
        "pesq": float(pesq(16000, c, e, "wb")),
        "stoi": float(stoi(c, e, 16000, extended=False)),
    }
