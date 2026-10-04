"""Verify the EXE's icon group and all image payloads against our multi-size ICO."""
from pathlib import Path
import struct
import sys
import importlib.util

spec = importlib.util.spec_from_file_location('windows_pe', Path(__file__).with_name('verify-windows.py'))
pe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pe)
exe = Path(sys.argv[1])
ico = Path(__file__).resolve().parent.parent / 'resources/windows/opencopper.ico'
data, optional, u32, file_offset = pe.read_pe(exe)
base = file_offset(u32(optional + 112 + 2 * 8))

def entries(relative):
    offset = base + relative
    count = sum(struct.unpack_from('<HH', data, offset + 12))
    return [struct.unpack_from('<II', data, offset + 16 + i * 8) for i in range(count)]

def resource(kind, identifier):
    offset = 0
    for desired in [kind, identifier]:
        matches = [value for key, value in entries(offset) if key == desired]
        assert len(matches) == 1 and matches[0] & 0x80000000
        offset = matches[0] & 0x7fffffff
    values = []
    for _, value in entries(offset):
        assert not value & 0x80000000
        address, size = struct.unpack_from('<II', data, base + value)
        start = file_offset(address)
        values.append(data[start:start + size])
    assert values and all(value == values[0] for value in values)
    return values[0]

original = ico.read_bytes()
expected = struct.unpack_from('<HHH', original)
assert expected[:2] == (0, 1)
group = resource(14, 1)  # GPUI and tray both load icon group 1.
assert struct.unpack_from('<HHH', group) == expected
sizes = []
for i in range(expected[2]):
    entry = original[6 + i * 16:6 + i * 16 + 16]
    compiled = group[6 + i * 14:6 + i * 14 + 14]
    assert entry[:4] == compiled[:4] and entry[6:12] == compiled[6:12], 'Icon dimensions or format changed'
    # PNG ICO entries can leave planes at zero; resource compilers normalize
    # the icon group to one plane without changing the actual PNG payload.
    assert struct.unpack_from('<H', entry, 4)[0] in (0, 1)
    assert struct.unpack_from('<H', compiled, 4)[0] == 1
    size, offset = struct.unpack_from('<II', entry, 8)
    identifier = struct.unpack_from('<H', compiled, 12)[0]
    assert resource(3, identifier) == original[offset:offset + size], 'Icon image changed'
    sizes.append(entry[0] or 256)
assert set(sizes) == {16, 20, 24, 32, 40, 48, 64, 96, 128, 256}
print(f'PASS: {exe}: icon group 1 and all {len(sizes)} image sizes match the supplied artwork')
