# Host Grotesk

The desktop uses the [Host Grotesk typeface](https://github.com/Element-Type/HostGrotesk) version 1.003, copyright 2023 The Host Grotesk Project Authors. The [SIL Open Font License 1.1](OFL-HostGrotesk.txt) accompanies these files and is included in the portable package.

These are static instances of the original variable TrueType file. Its SHA-256 is `74c77b8e850d58dd3d8b22e39111a73bef3450de9fb57018ef99119f2d484f5d`. FontTools 4.62.1 instantiated the weight axis at 450 for Text and 650 for Semibold, retaining all 404 Unicode mappings. The names and OS/2 weight fields reflect the instances. RustCapX embeds the two files at build time. It installs no system fonts and the build needs no font tools.

The source packager checks the exact file names and hashes. When changing either instance, also update the two entries in [source_bundle.py](../tools/source_bundle.py) after checking the source and notices.
