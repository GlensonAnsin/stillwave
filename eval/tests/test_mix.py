import numpy as np
from stillwave_eval.mix import mix_at_snr

def snr_db(clean, noisy):
    n = noisy - clean
    return 10 * np.log10(np.mean(clean**2) / np.mean(n**2))

def test_mix_hits_target_snr():
    rng = np.random.default_rng(0)
    clean = 0.05 * rng.standard_normal(48000)
    noise = 0.05 * rng.standard_normal(96000)
    for target in (-5, 0, 10):
        ref, noisy = mix_at_snr(clean, noise, target, np.random.default_rng(1))
        assert abs(snr_db(ref, noisy) - target) < 0.1

def test_short_noise_is_tiled():
    rng = np.random.default_rng(0)
    ref, noisy = mix_at_snr(0.05 * rng.standard_normal(48000), 0.05 * rng.standard_normal(1000), 5, rng)
    assert len(noisy) == 48000 == len(ref)

def test_no_clipping():
    rng = np.random.default_rng(0)
    ref, noisy = mix_at_snr(0.9 * rng.standard_normal(48000).clip(-1, 1), rng.standard_normal(48000), -5, rng)
    assert np.max(np.abs(noisy)) <= 0.99 + 1e-6
