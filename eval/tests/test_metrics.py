import numpy as np
from stillwave_eval.metrics import align, score

def speechlike(n=48000 * 3, seed=0):
    rng = np.random.default_rng(seed)
    t = np.arange(n) / 48000
    env = (np.sin(2 * np.pi * 3 * t) > 0) * 0.3
    return (env * np.sin(2 * np.pi * 180 * t) + 0.01 * rng.standard_normal(n)).astype(np.float32)

def test_align_removes_delay():
    x = speechlike()
    delayed = np.concatenate([np.zeros(960, np.float32), x])[: len(x)]
    y = align(x, delayed)
    assert np.allclose(y[2000:-2000], x[2000:-2000], atol=1e-6)

def test_perfect_enhancement_scores_high_stoi():
    x = speechlike()
    s = score(x, x.copy())
    assert s["stoi"] > 0.99
    assert s["pesq"] > 4.0
