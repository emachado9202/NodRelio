"""Check the actual archive, including Windows icon resources and Mac bundle metadata."""
import ctypes
import plistlib
import struct
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

platform = sys.argv[1]
archive = Path("dist") / ("nodrelio-" + platform)
if platform.startswith("macos-"):
    with zipfile.ZipFile(str(archive) + ".zip") as package:
        root = "NodRelio.app/Contents/"
        info = plistlib.loads(package.read(root + "Info.plist"))
        assert info["CFBundleIconFile"] == "NodRelio.icns"
        assert package.read(root + "Resources/NodRelio.icns") == Path("assets/NodRelio.icns").read_bytes()
elif platform.startswith("linux-"):
    with tarfile.open(str(archive) + ".tar.gz") as package:
        assert package.extractfile("./NodRelio.desktop").read() == Path("assets/NodRelio.desktop").read_bytes()
        assert package.extractfile("./NodRelio.svg").read() == Path("website/mark.svg").read_bytes()
elif platform.startswith("windows-"):
    with tempfile.TemporaryDirectory() as tmp:
        with zipfile.ZipFile(str(archive) + ".zip") as package:
            exe = package.extract("NodRelio.exe", tmp)
        # Read the resource table as data. Never execute the packaged program.
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        ptr = ctypes.c_void_p
        kernel.LoadLibraryExW.restype = ptr
        kernel.FindResourceW.restype = ptr
        kernel.LoadResource.restype = ptr
        kernel.LockResource.restype = ptr
        module = ptr(kernel.LoadLibraryExW(ctypes.c_wchar_p(exe), None, 2))
        assert module.value

        def resource(kind, rid):
            ref = ptr(kernel.FindResourceW(module, ptr(rid), ptr(kind)))
            assert ref.value, (kind, rid)
            size = kernel.SizeofResource(module, ref)
            data = ptr(kernel.LoadResource(module, ref))
            return ctypes.string_at(kernel.LockResource(data), size)

        try:
            group = resource(14, 1)
            count = struct.unpack_from("<H", group, 4)[0]
            icons = {}
            for i in range(count):
                width, height, _, _, _, _, _, rid = struct.unpack_from("<BBBBHHIH", group, 6 + 14 * i)
                assert width == height
                icons[width or 256] = resource(3, rid)
            assert {16, 24, 32, 48, 64, 128, 256} <= icons.keys()
            assert icons[256] == Path("assets/icon-256.png").read_bytes()
        finally:
            kernel.FreeLibrary(module)
else:
    raise ValueError("Unsupported platform")
print("Verified packaged icons for", platform)
