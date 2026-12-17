"""Write the native desktop wire-editing fixture to stdout with the repository codec."""
import argparse
from pathlib import Path
import subprocess


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--closed", action="store_true", help="include the final feedback wire")
    args = parser.parse_args()
    command = ["cargo", "run", "--release", "--locked", "--offline", "-p", "logisim-bench",
               "--", "wire-editing"]
    if args.closed:
        command.append("--closed")
    subprocess.run(command, cwd=Path(__file__).resolve().parents[3], check=True)
