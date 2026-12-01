import numpy as np

def mix_at_snr(clean, noise, snr_db, rng):
    """Return (clean_reference, noisy) with the requested SNR. Both are scaled together
    if peak normalisation is needed so the reference stays comparable."""
    clean = np.asarray(clean, dtype=np.float64)
    noise = np.asarray(noise, dtype=np.float64)
    if len(noise) < len(clean):
        noise = np.tile(noise, int(np.ceil(len(clean) / len(noise))))
    start = int(rng.integers(0, len(noise) - len(clean) + 1))
    n = noise[start:start + len(clean)]
    pc = np.mean(clean ** 2) + 1e-12
    pn = np.mean(n ** 2) + 1e-12
    scale = np.sqrt(pc / (pn * 10 ** (snr_db / 10)))
    noisy = clean + scale * n
    peak = np.max(np.abs(noisy))
    g = 0.99 / peak if peak > 0.99 else 1.0
    return (clean * g).astype(np.float32), (noisy * g).astype(np.float32)
