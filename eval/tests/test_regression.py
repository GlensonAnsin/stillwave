from check_regression import check

BASE = {"fan": {"dnsmos": 3.2, "stoi": 0.90, "pesq": 2.0, "n": 5}}

def test_pass_when_equal_or_better():
    assert check(BASE, {"fan": {"dnsmos": 3.3, "stoi": 0.91, "pesq": 2.0, "n": 5}}) == []

def test_fail_on_dnsmos_drop():
    msgs = check(BASE, {"fan": {"dnsmos": 3.1, "stoi": 0.90, "pesq": 2.0, "n": 5}})
    assert len(msgs) == 1 and "dnsmos" in msgs[0]

def test_fail_on_stoi_drop():
    assert check(BASE, {"fan": {"dnsmos": 3.2, "stoi": 0.85, "pesq": 2.0, "n": 5}})

def test_missing_category_fails():
    assert check(BASE, {})
