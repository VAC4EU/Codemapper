"""CSV of the coding systems of the legacy (v0) mappings and the latest revisions of the v1 and v2 mappings in database codemapper"""

import argparse
import subprocess
import sys
from pathlib import Path

QUERY = Path(__file__).with_name("mapping_coding_systems.sql")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--database", default="codemapper")
    parser.add_argument("-o", "--output", type=argparse.FileType("w"), default=sys.stdout)
    args = parser.parse_args()
    result = subprocess.run(
        ["psql", "-X", "-v", "ON_ERROR_STOP=1", "--csv", "-d", args.database, "-f", QUERY],
        check=True,
        capture_output=True,
        text=True,
    )
    args.output.write(result.stdout)


if __name__ == "__main__":
    main()
