"""Simplified Chinese (`zh:`) in the t! / tf! calls: placeholders and shortcuts must match the English text.

Many texts have no `zh:` yet and show in English. MISSING is how many: it may shrink, not grow (#3879).
"""
from importlib import import_module
from itertools import count
import re
import sys

tw = import_module('check-zh-tw')
MISSING = 179


def arguments(text):
    """The format arguments, `{:.0}` with its number as in `{0:.0}`: a translation may put them in another order."""
    n = count()
    return sorted((name or str(next(n))) + form for name, form in re.findall(r'(?<!\\u){(\w*)(:?[^{}]*)}', text))


def calls():
    for folder in ('src', 'common/src', 'plugins', 'ReShell'):
        for path in sorted((tw.ROOT / folder).rglob('*.rs')):
            if 'target' in path.relative_to(tw.ROOT).parts:
                continue
            name = path.relative_to(tw.ROOT).as_posix()
            source = path.read_text(encoding='utf-8')
            if name == 'common/src/lib.rs':
                source = source.split('#[cfg(test)]\nmod tests')[0]
            for m in tw.CALL.finditer(source):
                if not source[source.rfind('\n', 0, m.start()) + 1:m.start()].lstrip().startswith('//'):
                    line = source.count('\n', 0, m.start()) + 1
                    yield f'{name}:{line}', m[2], dict(tw.ARM.findall(m[3])).get('zh', '""')


def check(found):
    missing, errors = [], []
    for where, en, zh in found:
        if zh == '""':
            missing.append(f'{where} missing zh: {en}')
        elif arguments(en) != arguments(zh):
            errors.append(f'{where} format mismatch: {en} / {zh}')
        elif en.split(r'\t')[1:] != zh.split(r'\t')[1:]:
            errors.append(f'{where} shortcut mismatch: {en} / {zh}')
    return missing, errors


if __name__ == '__main__':
    # self-check
    assert arguments('{:.0} {}') == arguments('{1} {0:.0}') != arguments('{} {:.0}')
    assert [len(x) for x in check([('a', '"{n} x"', '"{n} y"'), ('b', '"x"', '""'), ('c', '"{n}"', '"n"'), ('d', r'"x\tF2"', '"y"')])] == [1, 2]
    missing, errors = check(calls())
    if len(missing) > MISSING or '--list' in sys.argv:
        print('\n'.join(missing))
    if len(missing) > MISSING:
        errors.append(f'{len(missing)} texts have no zh:, {MISSING} are allowed. Add zh: to the texts of your change.')
    elif len(missing) < MISSING:
        print(f'Only {len(missing)} texts have no zh: now, set MISSING to that.')
    print('\n'.join(errors + [f'{len(missing)} texts without zh:, {len(errors)} errors']))
    sys.exit(bool(errors))
