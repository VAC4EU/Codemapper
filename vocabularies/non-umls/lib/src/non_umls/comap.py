import os
import subprocess

from .errors import AlignmentError


def run(*args: str, stdin: bytes | None = None) -> bytes:
    """The output of `$COMAP_BIN` or `comap`"""
    command = [os.environ.get("COMAP_BIN", "comap"), *args]
    try:
        result = subprocess.run(command, input=stdin, stdout=subprocess.PIPE)
    except FileNotFoundError as e:
        raise AlignmentError(
            f"cannot run {command[0]}: put comap on the PATH or set COMAP_BIN"
        ) from e
    if result.returncode != 0:
        raise AlignmentError(f"{' '.join(command)} failed")
    return result.stdout
