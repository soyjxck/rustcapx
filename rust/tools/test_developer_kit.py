"""Metadata-only tests. Fixtures are byte tables with no machine code or entry point."""
import json
import struct
import unittest
from unittest import mock

import verify_package

import developer_kit as kit
from source_bundle import CRATES_IO, GIT_PACKAGES, PORTABLE_NOTICES


def headers(exports, library=b"kernel32.dll"):
    data = bytearray(2048)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, 128)
    data[128:134] = b"PE\0\0\x64\x86"
    struct.pack_into("<H", data, 134, 1)
    struct.pack_into("<HH", data, 148, 240, 0x2000)
    optional = 152
    struct.pack_into("<H", data, optional, 0x20B)
    struct.pack_into("<IIIII", data, optional + 108, 16, 512, 160, 1024, 40)
    struct.pack_into("<III", data, optional + 240 + 12, 512, 1536, 512)
    struct.pack_into("<IIIII", data, 512 + 20, len(exports), len(exports), 560, 604, 580)
    for i, text in enumerate(exports):
        struct.pack_into("<I", data, 560 + i*4, 1400 + i*4)
        struct.pack_into("<H", data, 580 + i*2, i)
        offset = 680 + i * 90
        struct.pack_into("<I", data, 604 + 4*i, offset)
        data[offset:offset+len(text)] = text
    struct.pack_into("<I", data, 1024 + 12, 1200)
    data[1200:1200+len(library)] = library
    return data


class PeChecks(unittest.TestCase):
    def test_host_uses_only_the_software_hud(self):
        def artifact(name, features, kind="lib"):
            return json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]},
                               "features": features, "fresh": True})

        host = artifact("rustcapx_host", ["hud"], "cdylib") + "\n"
        core = artifact("rustcapx", ["hud"])
        hud = host + core
        self.assertEqual(kit.sdk_artifacts(hud), [json.loads(host), json.loads(core)])
        for output in (host, core, host + artifact("rustcapx", []), host + artifact("rustcapx", ["desktop", "hud"]),
                       hud + "\n" + artifact("gpui_platform_windows", ["d3d11"])):
            with self.subTest(output=output), self.assertRaises(ValueError):
                kit.sdk_artifacts(output)

    def test_desktop_git_notices_do_not_cover_the_same_sdk_registry_crate(self):
        key = "async-task", "4.8.0"
        row = {"name": key[0], "version": key[1], "source": GIT_PACKAGES[key], "license files": "LICENSE"}
        self.assertEqual(kit.covered_registry_crates([row]), set())
        self.assertEqual(kit.covered_registry_crates([row, row | {"source": CRATES_IO}]), {key})

    def test_sample_must_have_waited_long_enough_to_pace_every_interval(self):
        timing = (b"rustcapx_host 0.2.0\r\n12 intervals with a limit of 60.00 frames per second:\r\n"
                  b"16.667 ms on average, 4.100 ms of it waiting\r\n")
        kit.check_measurements(timing)
        kit.check_measurements(timing.replace(b"16.667", b"20.123").replace(b"\r", b""))
        for bad in (b"12 intervals", timing.replace(b"12 intervals", b"112 intervals"),
                    timing.replace(b"16.667", b"1.100"), timing.replace(b"16.667", b"nan"),
                    timing.replace(b"60.00", b"59.00")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                kit.check_measurements(bad)

    def test_known_symbols(self):
        host = [b"rustcapx_host_pacer_create", b"rustcapx_host_hud_render"]
        layer = [b"vkNegotiateLoaderLayerInterfaceVersion"]
        self.assertEqual(kit.windows_library("rustcapx_host", headers(host)),
                         ["rustcapx_host_hud_render", "rustcapx_host_pacer_create"])
        self.assertEqual(kit.windows_library("rustcapx_vulkan_pacer", headers(layer)),
                         [layer[0].decode()])
        with self.assertRaises(ValueError):
            kit.windows_library("rustcapx_vulkan_pacer", headers(host))

    def test_rejects_extra_dependency_wrong_arch_or_out_of_section_references(self):
        host = [b"rustcapx_host_pacer_create", b"rustcapx_host_hud_render"]
        for lib in (b"NVML.dll", b"VULKAN-1.dll", b"vcruntime140.dll", b"custom.dll",
                    b"api-ms-win-../../driver.dll"):
            with self.subTest(lib=lib), self.assertRaises(ValueError):
                kit.windows_library("rustcapx_host", headers(host, lib))
        for offset, value in ((132, 0), (152, 0), (604, 0xFFFF_FFFF), (512+24, 10_000),
                              (560, 520), (564, 0), (580, 42), (512+20, 3),
                              (152+112+4*8, 1), (152+112+13*8, 1), (152+112+14*8, 1),
                              (152+112+8, 100_000)):
            broken = headers(host)
            struct.pack_into("<I", broken, offset, value)
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                kit.windows_library("rustcapx_host", broken)

    def test_duplicate_exports_or_missing_permitted_symbols(self):
        for exports in ([b"rustcapx_host_hud_render"],
                        [b"rustcapx_host_pacer_wait", b"rustcapx_host_pacer_wait"],
                        [b"rustcapx_host_hud_render", b"rustcapx_host_pacer_wait", b"other"],
                        [b"cfx_host_hud_render", b"cfx_host_pacer_wait"]):  # The former names.
            with self.subTest(symbols=exports), self.assertRaises(ValueError):
                kit.windows_library("rustcapx_host", headers(exports))

    def test_checksum_excludes_itself_and_depends_on_content(self):
        files = {"vulkan/manifest.json": b"{}", "host/host.h": b"v1"}
        initial = kit.checksums(files)
        files["SHA256SUMS.txt"] = initial
        self.assertEqual(kit.checksums(files), initial)
        files["host/host.h"] = b"v2"
        self.assertNotEqual(kit.checksums(files), initial)

    def test_export_set_follows_the_published_header(self):
        header = (kit.RUST / "host-sdk/include/rustcapx_host.h").read_bytes()
        symbols = kit.expected_exports("rustcapx_host", header)
        self.assertEqual(len(symbols), 16)
        self.assertIn("rustcapx_host_hud_set_rustburner", symbols)
        self.assertIn("rustcapx_host_hud_rustburner_status", symbols)
        self.assertIn("rustcapx_host_pacer_set_enabled", symbols)
        self.assertIn("rustcapx_host_pacer_wait", symbols)
        self.assertIn("rustcapx_host_hud_render", symbols)
        with self.assertRaises(ValueError):
            kit.expected_exports("rustcapx_host", header + header)

    def test_binding_notice_is_needed_even_when_missing_from_the_app(self):
        texts = [(kit.ROOT / name).read_bytes() for name in PORTABLE_NOTICES]
        files = {"LICENSE": (kit.ROOT / "LICENSE").read_bytes(),
                 "THIRD-PARTY-LICENSES.txt": b"\n" + b"\n".join(texts) + b"\n",
                 "Cargo.lock": b'[[package]]\nname="ash"\nversion="0.38"\n'
                               b'source="registry+https://github.com/rust-lang/crates.io-index"\n',
                 "SDK-DEPENDENCIES.tsv": b"name\tversion\tlicense\nash\t0.38\tMIT\n",
                 "DEPENDENCIES.tsv": b"name\tversion\tlicense files\n"}
        with self.assertRaises(ValueError):
            kit.check_notices(files)
        files["DEPENDENCIES.tsv"] = (b"name\tversion\tlicense files\tsource\n"
                                     b"ash\t0.38\tLICENSE\tgit+https://example.org/ash#unreviewed\n")
        with self.assertRaisesRegex(ValueError, "Unapproved source"):
            kit.check_notices(files)
        files["DEPENDENCIES.tsv"] = b"name\tversion\tlicense files\n"
        files["notices/ash-0.38/LICENSE"] = b"license text"
        kit.check_notices(files)
        with mock.patch.object(verify_package, "windows_inventory", return_value={}):
            with self.assertRaisesRegex(ValueError, "GPUI packaging is blocked"):
                kit.check_notices(files | {"Cargo.lock": (kit.ROOT / "Cargo.lock").read_bytes()})
        files["SDK-DEPENDENCIES.tsv"] += b"other\t1\tMIT\n"
        with self.assertRaises(ValueError):
            kit.check_notices(files)

    def test_kit_must_retain_portable_upstream_credits(self):
        for missing in PORTABLE_NOTICES:
            texts = [(kit.ROOT / n).read_bytes() for n in PORTABLE_NOTICES if n != missing]
            files = {"LICENSE": (kit.ROOT / "LICENSE").read_bytes(),
                     "THIRD-PARTY-LICENSES.txt": b"\n" + b"\n".join(texts) + b"\n"}
            with self.subTest(missing=missing), self.assertRaisesRegex(ValueError, "upstream notice"):
                kit.check_notices(files)

    def test_loader_terms_are_checked_separately_from_ash(self):
        files = kit.source_files()
        name = "notices/vulkan-headers-LICENSE.txt"
        self.assertIn(b"Apache License", files[name])
        self.assertIn(b"../notices/vulkan-headers-LICENSE.txt", files["vulkan-pacer/README.md"])
        for content in (None, b"unrelated license"):
            if content is None:
                del files[name]
            else:
                files[name] = content
            with self.subTest(content=content), self.assertRaisesRegex(ValueError, "vulkan-headers"):
                kit.inspect(files)


if __name__ == "__main__":
    unittest.main()
