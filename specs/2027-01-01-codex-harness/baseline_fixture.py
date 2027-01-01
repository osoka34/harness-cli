"""V0, local POSIX fixture. Only check trusted Python code. This is not a sandbox."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


BASE = "8c355c56445e28fb54f1f91ebda1f652243ddd1e"
START = {
    "tags.py": "def normalize(tag):\n    return tag\n",
    "mask.py": "def mask(token):\n    return token\n",
    "catalog.py": (
        "import tags\n\ndef catalog(items):\n"
        "    return [tags.normalize(item) for item in items]\n"
    ),
}
REFERENCE = {
    "tags.py": "def normalize(tag):\n    return tag.strip().lower()\n",
    "mask.py": (
        "def mask(token):\n"
        "    if len(token) <= 2:\n        return '*' * len(token)\n"
        "    return '*' * (len(token) - 2) + token[-2:]\n"
    ),
    "catalog.py": (
        "import tags\n\ndef catalog(items):\n"
        "    return list(dict.fromkeys(filter(None, map(tags.normalize, items))))\n"
    ),
}
# External inputs and expected outputs stay out of the candidate repository.
CASES = {
    "A": ("tags.normalize", [" Blue ", "\tRED\n", "a B", "", "  "],
          ["blue", "red", "a b", "", ""]),
    "B": ("mask.mask", ["", "x", "xy", "xyz", "fake-A0"],
          ["", "*", "**", "*yz", "*****A0"]),
    "C": ("catalog.catalog", [[], [" ", ""], [" Red", "blue", "RED ", "", " Green ", "BLUE"]],
          [[], [], ["red", "blue", "green"]]),
}


def git(repo, *args):
    env = dict(PATH=os.defpath, HOME=str(repo / ".git"), LC_ALL="C",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_ATTR_NOSYSTEM="1")
    for role in ("AUTHOR", "COMMITTER"):
        env[f"GIT_{role}_NAME"] = "Fixture"
        env[f"GIT_{role}_EMAIL"] = "fixture@example.invalid"
        env[f"GIT_{role}_DATE"] = "2000-01-01T00:00:00+00:00"
    return subprocess.check_output(
        [shutil.which("git") or "git", "-c", "core.hooksPath=" + os.devnull, *args],
        cwd=repo, env=env, text=True,
    ).strip()


def commit(repo, message):
    git(repo, "add", "--", *START)
    git(repo, "commit", "--no-gpg-sign", "-m", message)
    return git(repo, "rev-parse", "HEAD")


def initialize(repo):
    git(repo, "init", "--template=", "--initial-branch=main", "--object-format=sha1")
    for name, source in START.items():
        (repo / name).write_bytes(source.encode())
    sha = commit(repo, "test: initialize baseline")
    if sha != BASE:
        raise RuntimeError(f"unexpected baseline {sha}")


def check(repo, task):
    if task == "C" and check(repo, "A") != 0:
        return 2
    function, inputs, expected = CASES[task]
    module, name = function.split(".")
    source = repo / f"{module}.py"
    if source.is_symlink() or not source.is_file():
        raise ValueError(f"expected regular file {source}")
    # Only the candidate's output list can match. A failed implementation
    # returns JSON null, while unavailable dependencies and I/O still block.
    probe = f"""import contextlib, json, os, sys
cases = json.load(sys.stdin)
sys.path.insert(0, '.')
with open(os.devnull, 'w') as sink, contextlib.redirect_stdout(sink):
    try:
        if {task == "C"}:
            import tags
            normalize = tags.normalize
            tags.normalize = lambda x: 'via-a' if x == 'probe' else normalize(x)
        from {module} import {name}
        result = json.dumps([{name}(x) for x in cases])
    except (ModuleNotFoundError, OSError):
        raise
    except (Exception, SystemExit):
        result = 'null'
print(result)
"""
    if task == "C":
        inputs = inputs + [["probe"]]
        expected = expected + [["via-a"]]
    # -B prevents writes but the import machinery can still read stale bytecode.
    with tempfile.TemporaryDirectory(prefix="harness-cache-", dir="/tmp") as cache:
        output = subprocess.check_output(
            [sys.executable, "-IBS", "-X", f"pycache_prefix={cache}", "-c", probe],
            input=json.dumps(inputs), text=True, cwd=repo, env={"PATH": os.defpath}, timeout=5,
        )
    return int(json.loads(output) != expected)


def selftest(repo):
    initialize(repo)
    print("base", BASE)

    def expect(task, code):
        actual = check(repo, task)
        if actual != code:
            raise RuntimeError(f"{task}: expected {code}, got {actual}")
        print(task, ("GREEN", "RED", "BLOCKED")[actual])

    expect("A", 1)
    expect("B", 1)
    expect("C", 2)
    (repo / "mask.py").write_bytes(b"def mask(token):\n    return token[-1]\n")
    expect("B", 1)  # Candidate raises IndexError on the empty input.
    (repo / "mask.py").write_bytes(REFERENCE["mask.py"].encode())
    expect("B", 0)
    (repo / "mask.py").write_bytes(START["mask.py"].encode())
    (repo / "tags.py").write_bytes(REFERENCE["tags.py"].encode())
    print("with A", commit(repo, "test: apply reference A"))
    expect("A", 0)
    expect("C", 1)
    (repo / "catalog.py").write_bytes(REFERENCE["catalog.py"].encode())
    (repo / "mask.py").write_bytes(REFERENCE["mask.py"].encode())
    print("integrated", commit(repo, "test: apply references B and C"))
    for task in CASES:
        expect(task, 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("create", help="print the path of a fresh disposable repository")
    commands.add_parser("selftest", help="run the reference sequence twice and clean up")
    test = commands.add_parser("check", help="check a trusted working tree (0 GREEN, 1 RED, 2 BLOCKED)")
    test.add_argument("repo", type=Path)
    test.add_argument("task", choices=CASES)
    args = parser.parse_args()
    if args.action == "check":
        code = check(args.repo, args.task)
        print(args.task, ("GREEN", "RED", "BLOCKED (requires A)")[code])
        return code
    if args.action == "create":
        repo = Path(tempfile.mkdtemp(prefix="harness-v0-", dir="/tmp")).resolve()
        try:
            initialize(repo)
        except BaseException:
            shutil.rmtree(repo)
            raise
        print(repo)
    else:
        for _ in range(2):
            with tempfile.TemporaryDirectory(prefix="harness-v0-", dir="/tmp") as directory:
                selftest(Path(directory).resolve())


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, subprocess.SubprocessError, ValueError) as error:
        print("BLOCKED:", error, file=sys.stderr)
        sys.exit(2)
