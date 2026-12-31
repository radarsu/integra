# The compiler

What compiles this repository: Blood 0.0.28 with the two patches in this folder. The published compiler compiles every
package here too (measured on 0.0.25), but for the game's browser client, and needs 17 to 19 GB for one build of a whole game where the
patched one needs 7 to 8.

| Patch | What it changes |
| --- | --- |
| `0001-trim-unit-tables.patch` | A compiled function's stored tables keep only the types and names its body reads. The published compiler stores with each everything it met while laying their types out, which for a function that takes a world is the whole game's types, and holds them all until the program is linked. What is built is the same, byte for byte. |
| `0002-origin-query-limit.patch` | A closure may be made in a function whose arguments hold more than 4,096 types (262,144 now). The published compiler gives up counting there and refuses the function with `second_class_closure`. |

`build.sh <dir>` fetches the published compiler and the source of the same release, applies the patches, and builds the
source with that compiler: 4 to 13 minutes, up to 8 GB of memory (`BLOOD_JOBS=2`). The compiler finds its standard
library beside itself, so the folder stays whole; link `<dir>/blood` onto the path.

To raise the version: the version, commit and checksums at the head of `build.sh`, each patch dropped once the release
holds it, `blood pkg update` for `package.lock`, then the tests.
