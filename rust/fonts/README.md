# Host Grotesk

The desktop uses the [Host Grotesk typeface](https://github.com/Element-Type/HostGrotesk) version 1.003, copyright 2023 The Host Grotesk Project Authors. The [SIL Open Font License 1.1](OFL-HostGrotesk.txt) accompanies these files and is included in the portable package. Its copyright notice declares no Reserved Font Name, so these modified versions may keep the name of the original.

RustCapX embeds the two files at build time. It installs no system fonts and the build needs no font tools.

## How the files were made

1. Both are static instances of the original variable TrueType file. Its SHA-256 is `74c77b8e850d58dd3d8b22e39111a73bef3450de9fb57018ef99119f2d484f5d`. FontTools 4.62.1 instantiated the weight axis at 450 for Text and 650 for Semibold, retaining all 404 Unicode mappings. The names and OS/2 weight fields reflect the instances.
2. Neither weight has a name of its own in the original, so the instances came without a value for the weight axis in their `STAT` table. DirectWrite then took both files for weight 1 and thickened Text instead of using Semibold. Each `STAT` table now has a format 1 axis value for `wght`, 450 in Text and 650 in Semibold, which takes its name from name ID 17. Only this table, the table directory and the checksums changed.

The test `semibold_text_uses_the_bundled_semibold_face` in [shell.rs](../src/desktop/shell.rs) asks DirectWrite which file it draws with.

The source packager checks the exact file names and hashes. When changing either instance, also update the two entries in [source_bundle.py](../tools/source_bundle.py) after checking the source and notices.
