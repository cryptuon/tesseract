"""Exercise the advisory compile step without installing the beta."""

import subprocess
from pathlib import Path

import pytest
import yaml


@pytest.mark.parametrize("fail", [False, True])
def test_vyper_beta_job(tmp_path, fail):
    workflow = Path(__file__).parents[1] / ".github/workflows/pr-checks.yml"
    job = yaml.safe_load(workflow.read_text())["jobs"]["vyper-0-5-beta"]
    assert job["name"] == "vyper-0.5-beta"
    assert job["continue-on-error"] is True
    assert any("vyper==0.5.0b3" in step.get("run", "") for step in job["steps"])

    contracts = tmp_path / "contracts"
    contracts.mkdir()
    for name in ("A.vy", "B.vy", "C.vy"):
        (contracts / name).touch()
    compiler = tmp_path / "vyper"
    compiler.write_text(
        '#!/bin/sh\nif [ "$FAIL" = 1 ] && [ "$1" != contracts/C.vy ]; then\n'
        '  echo "compiler error in $1" >&2\n  exit 1\nfi\n'
        'echo "$1" >> compiled\n'
    )
    compiler.chmod(0o755)
    result = subprocess.run(
        ["bash", "-e", "-c", job["steps"][-1]["run"]],
        cwd=tmp_path,
        env={"PATH": f"{tmp_path}:/usr/bin", "FAIL": str(int(fail))},
        capture_output=True,
        text=True,
    )
    assert result.returncode == int(fail)
    assert "contracts/C.vy" in (tmp_path / "compiled").read_text()
    if fail:
        for name in ("A.vy", "B.vy"):
            assert f"compiler error in contracts/{name}" in result.stderr
