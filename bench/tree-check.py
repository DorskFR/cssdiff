"""Compares the accessible names of `cssdiff a11y --tree --json` with Chrome's
accessibility tree (chrome-names.mjs ... all), element by element.

usage: python3 -I bench/tree-check.py chrome-all.json cssdiff-tree.json
"""

import json
import sys

chrome = json.load(open(sys.argv[1]))
trees = json.load(open(sys.argv[2]))
same = differ = 0
for tree in trees:
    theirs = chrome.get(tree["page"], {})
    for node in tree["nodes"]:
        if node["path"] not in theirs:
            continue
        name = " ".join(theirs[node["path"]][1].split())
        if name == node["name"]:
            same += 1
        else:
            differ += 1
            print(f"  {tree['page']} {node['path']} {node['role']}: cssdiff {node['name']!r}, Chrome {name!r}")
print(f"names: {same} identical, {differ} different")
