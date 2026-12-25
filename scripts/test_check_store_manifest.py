"""Self-check of check-store-manifest.py against the Store's rules (#2197): python scripts/test_check_store_manifest.py"""
import pathlib, runpy

c = runpy.run_path(str(pathlib.Path(__file__).with_name("check-store-manifest.py")))
BASE = {"name": '"Fixture"', "description": '"Synthetic"', "category": '"Tools"', "version": '"1.0.0"',
        "download": '"https://example.invalid/f.zip"', "sha256": '"' + "a" * 64 + '"', "icon": '"icon.png"'}

def ok(**change):
    text = "\n".join(f"{k} = {v}" for k, v in {**BASE, **change}.items())
    try:
        return not c["validate"](c["parse"](text))
    except ValueError:
        return False

assert ok()
assert ok(category='"tools"') and ok(custom_metadata="42")
assert ok(permissions='["a, b", "c",]') and ok(name='"' + '\\"' * 64 + '"')
for bad in ({"name": '"   "'}, {"video": '""'}, {"screenshots": '"store/preview.png"'},
            {"permissions": '["   "]'}, {"icon": '["x"]'}, {"name": '"' + "a" * 65 + '"'}):
    assert not ok(**bad), bad
print("OK")
