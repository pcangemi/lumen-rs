#!/bin/zsh
# Build Lumen.app with its models and textures inside: mac/build.sh [folder]
#
# The files are cloned, so on an APFS disk they take no more room. With PROBE=1 the app also
# contains the checks of mac/Probe, for tests only.
set -euo pipefail
root=${0:A:h:h}
out=${1:-$root/target/mac}
target=${CARGO_TARGET_DIR:-$root/target}
app=$out/Lumen.app
# The tools of Xcode, even when the command line ones are selected.
unset SDKROOT
export DEVELOPER_DIR=${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}
export MACOSX_DEPLOYMENT_TARGET=15.0

(cd $root/mac/engine && CARGO_TARGET_DIR=$target cargo build --release --lib --offline)

work=$(mktemp -d)
trap 'rm -rf $work' EXIT
sources=($root/mac/Sources/*.swift)
flags=(-O -whole-module-optimization)
if [[ -n ${PROBE:-} ]]; then
  sources+=($root/mac/Probe/*.swift)
  flags=(-Onone -D PROBE)
fi
mkdir $work/texts
xcrun --sdk macosx swiftc $flags -emit-localized-strings -emit-localized-strings-path $work/texts -parse-as-library -swift-version 5 -enable-bare-slash-regex -module-name Lumen \
  -target arm64-apple-macosx$MACOSX_DEPLOYMENT_TARGET -import-objc-header $root/mac/Sources/lumen.h \
  $sources $target/release/liblumen_engine.a \
  -framework Metal -framework QuartzCore -framework CoreGraphics -framework Foundation -lc++ \
  -o $work/Lumen

contents=$app/Contents
mkdir -p $contents/MacOS $contents/Resources
cp $work/Lumen $contents/MacOS/Lumen
cp $root/mac/Info.plist $contents/Info.plist
[[ -f $root/mac/AppIcon.icns ]] && cp $root/mac/AppIcon.icns $contents/Resources/
# Both languages, or a failure when a text has no English version.
python3 -I $root/mac/texts/check.py $work/texts $contents/Resources

# Everything that a home needs, laid out like the repository.
kept=(
  scenes/catalogue
  assets/environments/sources.json
  assets/models/{plan-models,dressing,families,lamps}.json assets/models/{tea_set_01,potted_plant_02,potted_plant_04}
  assets/textures/{grains,moods,surfaces}.json assets/textures/{coastal,oak.jpg}
  .runtime/assets/{plan,surfaces,grains,environments}
  .runtime/arrangements .runtime/oidn/lib .runtime/studio/{photos,models}
)
for item in $kept; do
  mkdir -p $contents/Resources/Lumen/${item:h}
  rm -rf $contents/Resources/Lumen/$item
  cp -cR $root/$item $contents/Resources/Lumen/$item
done
# Every list that the engine reads at run time must be in the app.
for list in $(grep -rhoE 'join\("assets/[a-z_/-]+\.json"\)' $root/src/scene/plan $root/src/light_environment.rs $root/mac/engine/src |
  grep -oE 'assets/[^"]+' | sort -u); do
  [[ -f $contents/Resources/Lumen/$list ]] || { print -u2 "error: $list is not in the app"; exit 1 }
done
codesign --force --sign - $app 2>&1 | grep -v "replacing existing signature" || true
print "$app"
