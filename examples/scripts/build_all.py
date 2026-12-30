"""Rebuild all shared libraries, then the sixteen runnable Slew examples."""

from __future__ import annotations

import argparse

import build_basic
import build_course_pipeline
import build_course_single
import build_g16
import build_libraries
import build_lumen_soc
import verify_lumenos
from common import golden_option, host, open_project


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="Rebuild twice and run all simulation checks")
    parser.add_argument("--quick", action="store_true", help="Skip the long LumenOS boot and shell suite")
    golden_option(parser)
    args = parser.parse_args()
    with host() as ctx:
        build_libraries.build_all(ctx, args.verify)
        for builder in (build_basic, build_g16, build_course_single, build_course_pipeline):
            builder.build_all(ctx, args.verify, args.golden_dir)
        output = build_lumen_soc.PROJECT
        build_lumen_soc.build(ctx.client, build_lumen_soc.FIRMWARE, output, verify=args.verify)
        if args.verify:
            if args.quick:
                with open_project(ctx.client, output) as project:
                    verify_lumenos.inspect(project, output)
                    verify_lumenos.start(project.simulation)
            else:
                verify_lumenos.verify(ctx, jobs=4, compare=False)


if __name__ == "__main__":
    main()
