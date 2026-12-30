"""Rebuild all shared libraries, then the seventeen runnable Slew examples."""

from __future__ import annotations

import argparse

import build_basic
import build_course_pipeline
import build_course_single
import build_g16
import build_libraries
import build_lumen_soc
import verify_lumenos
from common import EXAMPLES, LIBRARY, golden_option, host, open_project, sdk


def verify_corpus(client: sdk.Client) -> None:
    """Count every saved definition, including repeated library snapshots on each board."""
    boards = ["adder", "counter", "instruments", "register-file", "game", "ping-pong", *build_course_single.BOARDS]
    pipelines = {board.stem: board for board in build_course_pipeline.BOARDS}
    files = [LIBRARY / f"{name}.lrs" for name in build_libraries.LIBRARIES]
    files.extend(EXAMPLES / f"{name}.lrs" for name in [*boards, *pipelines])
    files.append(build_lumen_soc.PROJECT)
    crossings = tunnels = forward = detours = boundary = hits = definitions = mains = 0
    for path in files:
        with open_project(client, path) as project:
            # Document mode has a separate baseline from the per-build static caption checks.
            report = project.metrics(quality=True, labels="measured")
            for sheet in report["circuits"]:
                layout = sheet["layout"]
                if layout["unrelated_wire_label_collisions"] or layout["label_overlaps"]:
                    raise ValueError(f"Obstructed document labels in {path.name} {sheet['name']}")
            if path.stem in pipelines:
                board = pipelines[path.stem]
                build_course_pipeline.check_routes(board, report["circuits"], project)
                mains += next(c["wire_crossings"] for c in report["circuits"] if c["is_main"])
            totals = report["totals"]
            definitions += totals["circuits"]
            crossings += totals["wire_crossings"]
            tunnels += totals["tunnels"]
            boundary += totals["boundary_hugging_wires"]
            forward += totals["forward_backtracks"]
            detours += totals["high_detour_pairs"]
            hits += totals["wire_label_collisions"]
    summary = (
        f"{len(files)} files, {definitions} definitions, {crossings} crossings ({mains} on pipeline mains), "
        f"{tunnels} tunnels, {boundary} boundary segments, {forward} forward backtracks, "
        f"{detours} high-detour pairs, {hits} document hits"
    )
    if (
        mains > 700
        or crossings > 12944
        or tunnels > 3343
        or boundary > 274
        or forward >= 268
        or detours >= 79
        or hits > 38
    ):
        raise ValueError(f"Routing regression in examples: {summary}")
    print(summary)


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
            verify_corpus(ctx.client)
            if args.quick:
                with open_project(ctx.client, output) as project:
                    verify_lumenos.inspect(project, output)
                    verify_lumenos.start(project.simulation)
            else:
                verify_lumenos.verify(ctx, jobs=4, compare=False)


if __name__ == "__main__":
    main()
