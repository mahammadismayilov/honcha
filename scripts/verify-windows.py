"""Validate the actual PE manifest, including Linux cross-compiled executables."""
from pathlib import Path
import struct
import sys
import xml.etree.ElementTree as ET


def read_pe(path):
    data = Path(path).read_bytes()

    def u16(offset):
        return struct.unpack_from("<H", data, offset)[0]

    def u32(offset):
        return struct.unpack_from("<I", data, offset)[0]

    assert data[:2] == b"MZ", "Not a Windows executable"
    pe = u32(0x3C)
    assert data[pe:pe + 4] == b"PE\0\0", "Invalid PE header"
    assert u16(pe + 4) == 0x8664, "Expected x64 executable"
    optional = pe + 24
    assert u16(optional) == 0x20B, "Expected PE32+"
    section_table = optional + u16(pe + 20)

    def file_offset(rva):
        for i in range(u16(pe + 6)):
            section = section_table + i * 40
            address = u32(section + 12)
            size = max(u32(section + 8), u32(section + 16))
            if address <= rva < address + size:
                return u32(section + 20) + rva - address
        raise AssertionError("Invalid resource address")

    return data, optional, u32, file_offset


def manifest_from_exe(path):
    data, optional, u32, file_offset = read_pe(path)
    def u16(offset):
        return struct.unpack_from("<H", data, offset)[0]

    resource_rva = u32(optional + 112 + 2 * 8)
    assert resource_rva, "No embedded resources: Windows manifest is missing"
    resource_base = file_offset(resource_rva)

    def entries(relative):
        directory = resource_base + relative
        count = u16(directory + 12) + u16(directory + 14)
        return [(u32(directory + 16 + i * 8), u32(directory + 20 + i * 8))
                for i in range(count)]

    def child(relative, identifier):
        matches = [target for name, target in entries(relative) if name == identifier]
        assert len(matches) == 1, f"Missing or duplicate resource ID {identifier}"
        assert matches[0] & 0x80000000, "Expected resource directory"
        return matches[0] & 0x7FFFFFFF

    languages = entries(child(child(0, 24), 1))  # RT_MANIFEST, executable ID 1
    assert languages, "Manifest has no language resource"
    for _, target in languages:
        assert not target & 0x80000000, "Expected resource data"
        entry = resource_base + target
        offset = file_offset(u32(entry))
        yield data[offset:offset + u32(entry + 4)]


def imports_from_exe(path):
    data, optional, u32, file_offset = read_pe(path)
    import_rva = u32(optional + 112 + 8)
    assert import_rva, "No PE import directory"
    descriptor = file_offset(import_rva)
    imports = {}
    while any(data[descriptor:descriptor + 20]):
        dll_offset = file_offset(u32(descriptor + 12))
        dll = data[dll_offset:data.index(b"\0", dll_offset)].decode("ascii")
        thunk = file_offset(u32(descriptor) or u32(descriptor + 16))
        symbols = set()
        while True:
            value = struct.unpack_from("<Q", data, thunk)[0]
            if not value:
                break
            if not value & (1 << 63):
                name = file_offset(value) + 2  # two-byte import hint
                symbols.add(data[name:data.index(b"\0", name)].decode("ascii"))
            thunk += 8
        imports[dll.lower()] = symbols
        descriptor += 20
    return imports


def verify(path):
    for raw in manifest_from_exe(path):
        root = ET.fromstring(raw)
        assemblies = root.findall(".//{urn:schemas-microsoft-com:asm.v1}dependentAssembly/{urn:schemas-microsoft-com:asm.v1}assemblyIdentity")
        assert any(a.get("name") == "Microsoft.Windows.Common-Controls"
                   and a.get("version") == "6.0.0.0"
                   and a.get("publicKeyToken") == "6595b64144ccf1df"
                   for a in assemblies), "Common Controls v6 dependency is missing"
        assert root.find(".//{http://schemas.microsoft.com/SMI/2016/WindowsSettings}dpiAwareness").text == "PerMonitorV2"
    imports = imports_from_exe(path)
    symbols = set().union(*imports.values())
    assert "D3DCompileFromFile" not in symbols, "Nonportable shader loader: reads build-machine shader paths"
    assert "D3DCompile" in symbols, "Embedded-source shader compiler is missing"
    data = Path(path).read_bytes()
    for entry in (b"emoji_rasterization_vertex", b"emoji_rasterization_fragment", b"quad_vertex", b"quad_fragment"):
        assert entry in data, f"Embedded shader source is missing: {entry!r}"
    assert not any(dll.startswith("vcruntime") or dll.startswith("msvcp") for dll in imports), "A separate Visual C++ runtime is required"
    print(f"PASS: {path}: manifest, embedded shaders, memory compiler, static CRT")


if __name__ == "__main__":
    verify(sys.argv[1])
