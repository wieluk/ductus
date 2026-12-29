#!/usr/bin/env python3
"""Writes the English words that search knows, and their license, to crates/ductus-search/words.

    word-list.py

One word per line, sorted by bytes: every form of the words of SCOWL's American English dictionary
that has at least MIN letters. Names keep their capital. Only needed to change the list.
"""
import hashlib
import re
import urllib.request
from pathlib import Path

SOURCE = "https://raw.githubusercontent.com/LibreOffice/dictionaries/master/en/"
FILES = {
    "en_US.aff": "e746c882dd6f303c2c46e7452804b9201115a6942cfeb15f18f8edf774d2e24e",
    "en_US.dic": "f0b1a234bd178bdd01875b2a392a9647f888b8fe879f79c52aae62c2759b3647",
    "README_en_US.txt": "168b4c01cb841f766a72f310b065c04d09cff46376c37a81d799593ce751c371",
}
# One less than the shortest word search looks for: a letter may be missing in the ink.
MIN = 7


def fetch(name):
    with urllib.request.urlopen(SOURCE + name) as reply:
        data = reply.read()
    if hashlib.sha256(data).hexdigest() != FILES[name]:
        raise SystemExit(f"{name} is not the file this script was written for")
    return data.decode()


def affixes(text):
    """Flag -> (is a prefix, goes with the other kind, [(cut off, put on, only after)])."""
    rules = {}
    for line in text.splitlines():
        parts = line.split()
        if not parts or parts[0] not in ("PFX", "SFX"):
            continue
        prefix, flag = parts[0] == "PFX", parts[1]
        if flag not in rules:
            rules[flag] = (prefix, parts[2] == "Y", [])
            continue
        cut, put, only = parts[2:5]
        only = re.compile("^" + only if prefix else only + "$")
        rules[flag][2].append(("" if cut == "0" else cut, "" if put == "0" else put, only))
    return rules


def forms(word, flags, rules):
    yield word
    used = [rules[f] for f in flags if f in rules]
    ends = []
    for prefix, both, changes in used:
        if not prefix:
            for cut, put, only in changes:
                if only.search(word) and word.endswith(cut):
                    ends.append((both, word[: len(word) - len(cut)] + put))
    yield from (w for _, w in ends)
    for prefix, both, changes in used:
        if prefix:
            for _, put, _ in changes:
                yield put + word
                yield from (put + w for other, w in ends if both and other)


def main():
    rules = affixes(fetch("en_US.aff"))
    words = set()
    for line in fetch("en_US.dic").splitlines()[1:]:
        word, _, flags = line.partition("/")
        if "!" not in flags:
            words.update(forms(word, flags, rules))
    letters = re.compile("[A-Z]?[a-z]+")
    words = sorted(w for w in words if len(w) >= MIN and letters.fullmatch(w))
    out = Path(__file__).resolve().parent.parent / "crates/ductus-search/words"
    (out / "en.txt").write_text("\n".join(words) + "\n")
    (out / "LICENSE").write_text(fetch("README_en_US.txt"))
    print(len(words), "words")


if __name__ == "__main__":
    main()
