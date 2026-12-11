#!/usr/bin/env python3
"""Writes the tests of an Xcode result bundle as JUnit XML, for Codecov's test analytics.

Usage: xcresult-junit.py <bundle.xcresult | tests.json> <junit.xml>

A .json source is the output of `xcrun xcresulttool get test-results tests`.
"""

import json
import subprocess
import sys
import xml.etree.ElementTree as ET


def load(source):
    if source.endswith(".json"):
        with open(source, encoding="utf-8") as file:
            return json.load(file)
    command = ["xcrun", "xcresulttool", "get", "test-results", "tests", "--path", source]
    return json.loads(subprocess.run(command, check=True, capture_output=True, text=True).stdout)


def seconds(node):
    if "durationInSeconds" in node:
        return float(node["durationInSeconds"])
    # Older schemas only have the text, formatted in the runner's locale ("0,3s").
    try:
        return float(node.get("duration", "").rstrip("s").replace(",", "."))
    except ValueError:
        return 0.0


def messages(node, kind):
    for child in node.get("children", []):
        if child["nodeType"] == kind:
            yield child["name"]
        else:
            yield from messages(child, kind)


def cases(node, suite):
    kind = node["nodeType"]
    if kind == "Test Case":
        yield ".".join(suite), node
        return
    if kind in ("Unit test bundle", "UI test bundle", "Test Suite"):
        suite = [*suite, node["name"]]
    for child in node.get("children", []):
        yield from cases(child, suite)


def junit(results):
    suites = {}
    for top in results.get("testNodes", []):
        for suite, case in cases(top, []):
            suites.setdefault(suite, []).append(case)
    root = ET.Element("testsuites")
    totals = {"tests": 0, "failures": 0, "skipped": 0}
    for name, members in suites.items():
        element = ET.SubElement(root, "testsuite", name=name)
        counts = {"tests": len(members), "failures": 0, "skipped": 0}
        took = 0.0
        for case in members:
            time = seconds(case)
            took += time
            testcase = ET.SubElement(
                element, "testcase", classname=name, name=case["name"], time=f"{time:.3f}"
            )
            result = case.get("result")
            if result == "Skipped":
                counts["skipped"] += 1
                found = list(messages(case, "Skip Message"))
                ET.SubElement(testcase, "skipped", message=found[0] if found else "Skipped")
            # Anything else, e.g. "unknown" when the test host went before a test ran, didn't pass.
            elif result not in ("Passed", "Expected Failure"):
                counts["failures"] += 1
                found = list(messages(case, "Failure Message"))
                failure = ET.SubElement(
                    testcase, "failure", message=found[0] if found else f"Result: {result or 'none'}"
                )
                failure.text = "\n".join(found)
        for key, value in counts.items():
            element.set(key, str(value))
            totals[key] += value
        element.set("time", f"{took:.3f}")
    for key, value in totals.items():
        root.set(key, str(value))
    return ET.ElementTree(root)


def main(arguments):
    if len(arguments) != 3:
        print(__doc__.strip(), file=sys.stderr)
        return 64
    tree = junit(load(arguments[1]))
    ET.indent(tree)
    tree.write(arguments[2], encoding="utf-8", xml_declaration=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
