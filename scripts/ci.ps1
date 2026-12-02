$ErrorActionPreference = "Stop"
$env:Path += ";$env:USERPROFILE\.cargo\bin"
cargo test --workspace -- --test-threads=1
if ($LASTEXITCODE) { exit 1 }
cargo test -p stillwave-core --no-default-features --features model-standard --test latency --test denoiser_deepfilter -- --test-threads=1
if ($LASTEXITCODE) { exit 1 }
cargo build --release -p stillwave-cli
if ($LASTEXITCODE) { exit 1 }

node --test crates/stillwave-app/ui/format.test.js
if ($LASTEXITCODE) { exit 1 }

$env:PYTHONPATH = "eval"
eval/.venv/Scripts/python -m pytest eval/tests -q
if ($LASTEXITCODE) { exit 1 }

if ((Test-Path eval/data/set/manifest.csv) -and (Test-Path eval/baseline.json)) {
    eval/.venv/Scripts/python eval/run_eval.py --jobs 4 --exe target/release/stillwave.exe
    if ($LASTEXITCODE) { exit 1 }
    eval/.venv/Scripts/python eval/check_regression.py eval/baseline.json eval/out/results.json
    if ($LASTEXITCODE) { exit 1 }
} else {
    Write-Warning "eval set or eval/baseline.json missing; skipping score regression (see docs/krisp-comparison.md and plan Task 7 Step 5)"
}
