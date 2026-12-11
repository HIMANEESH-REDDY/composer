"""Hash-bound no-model smoke test of the development graph CLI."""
from pathlib import Path
import hashlib
import re
import subprocess
import sys
import tempfile


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit("usage: check_packaged_graph_cli.py <executable> <sha256>")
    exe = Path(sys.argv[1]).resolve(strict=True)
    expected = sys.argv[2]
    if not exe.is_file() or not re.fullmatch(r"[a-f0-9]{64}", expected):
        raise RuntimeError("invalid binary or digest")
    if hashlib.sha256(exe.read_bytes()).hexdigest() != expected:
        raise RuntimeError("graph constructor digest mismatch")

    def reject(args: list[str], message: str, cwd: Path) -> None:
        result = subprocess.run(
            [str(exe), *args], cwd=cwd, capture_output=True, timeout=15,
            encoding="utf-8", errors="replace",
        )
        if result.returncode == 0 or message not in result.stderr or result.stdout.strip():
            raise RuntimeError(f"expected rejection: {message}; exit={result.returncode}")

    with tempfile.TemporaryDirectory(prefix="composer-graph-smoke-") as tmp:
        folder = Path(tmp)
        invalid = folder / "invalid.json"
        invalid.write_text("{", encoding="utf-8")
        too_large = folder / "large.json"
        with too_large.open("wb") as f:
            f.truncate(2 * 1024 * 1024 + 1)
        reject([], "usage: composer-discovered-graph", folder)
        for mode in ("discover", "construct"):
            reject([mode, "not-used", str(invalid)], "EOF", folder)
            reject([mode, "not-used", str(too_large)], "invalid request file", folder)
        if {p.name for p in folder.iterdir()} != {"invalid.json", "large.json"}:
            raise RuntimeError("rejected input created unexpected files")
    print("PASS graph CLI SHA-256, usage, malformed JSON and oversized request rejection (5 cases)")


if __name__ == "__main__":
    main()
