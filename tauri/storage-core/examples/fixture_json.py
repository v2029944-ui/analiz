"""Stream large arrays when generating SQLite benchmark fixtures."""

import json
from collections.abc import Iterable
from typing import TextIO


def write_json_array(output: TextIO, values: Iterable[object]) -> None:
    """Write a compact JSON array without retaining all its rows in memory."""
    output.write("[")
    for index, value in enumerate(values):
        if index:
            output.write(",")
        output.write(json.dumps(value, separators=(",", ":")))
    output.write("]")
