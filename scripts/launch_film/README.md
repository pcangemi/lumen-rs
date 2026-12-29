# The launch film

Two minutes that present Lumen. Everything it shows is real: homes are traced by the engine of the
app, windows are those of the app in English, and the figures (areas, openings, placements tried)
are the ones that Lumen gives for House 215 of the catalogue.

| File | Role |
| --- | --- |
| `score.py` | Synthesises the music, 120 beats a minute. No sample is used. |
| `shots.json` | What the engine films: home, room, movement of the camera, height of the section |
| `film.html`, `film.css`, `film.js` | The edit. `seek(seconds)` draws the image of any moment |
| `render.mjs` | Opens the edit in a Chrome of its own and saves every image |
| `plan_sheet.py` | Draws a home of the catalogue as an architect's sheet, to import it in the app |

## Making it again

```sh
WORK=/somewhere/work
python scripts/launch_film/score.py score.wav

# 1. Images of homes. The home that furnishes itself needs its empty version.
mkdir -p .runtime/film
jq '.arrange = false' scenes/catalogue/villa-215.plan.json > .runtime/film/villa-215-bare.plan.json
cd mac/engine && cargo build --release --example film_shots && cd ../..
LUMEN_ROOT=$PWD mac/engine/target/release/examples/film_shots scripts/launch_film/shots.json $WORK/shots

# 2. Views of the app, in $WORK/app: plan.png, icon.png, import/, edit/ and visit/,
#    and the covers of the catalogue in $WORK/covers.
python scripts/launch_film/plan_sheet.py scenes/catalogue/villa-215.plan.json $WORK/app/plan.png

# 3. The film. `--still 38.1 97.5` draws a few moments only.
node scripts/launch_film/render.mjs $WORK frames
ffmpeg -framerate 60 -i frames/%05d.jpg -i score.wav -c:v libx264 -crf 17 -preset slow \
  -pix_fmt yuv420p -af volume=-4dB -c:a aac -b:a 256k -shortest -movflags +faststart lumen.mp4
```

Before filming, run the same shots with `"frames": 0`: the tool then only walks the way, and prints
for a few moments of each shot the share of the image hidden by what stands right before the lens.

Every step keeps the images it already made, so it can be stopped and started again.

## Before showing it in public

Some of the furniture comes from sources whose licence does not cover commercial use: see
`assets/CREDITS.md`. Those pieces have to be cleared, or replaced and filmed again, first.
