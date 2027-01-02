setup:
    # cargo install cargo-all-features
    cargo binstall cargo-nextest --secure

check:
    cargo check
    cargo check --tests
    cargo check --features debug,perfs,tracker,test
    cargo bench --workspace --features oc_world_server/bench --no-run
    cargo clippy

make-caches:
    cargo build
    cargo build --features debug,perfs
    cargo build --features test
    cargo build --tests
    cargo build --release
    just check

serve-minidblue:
    cargo run --bin oc_world_server --features debug -- \
      ./mods/std1 ./examples/minidblue --snapshot ./examples/minidblue.snapshot

serve-world1:
    cargo run --bin oc_world_server --features debug -- \
      ./mods/std1 ./examples/world1 --snapshot ./examples/world1.snapshot

gui *args:
    cargo run --bin oc_battle_gui {{ args }} -- network 127.0.0.1:6589

# Record battle of local server into given file (stop with Ctrl+C or at battle end)
record file *args:
    cargo run --bin oc_record -- 127.0.0.1:6589 {{ file }} {{ args }}

# Run embedded game (args like example: mod, world, deployments...) and record it
record-embedded file *args:
    cargo run --bin oc_battle_gui -- embedded {{ args }} --record {{ file }}

# Upgrade player files (games, world states, records, cache) to current game version. Optional
# argument: application folder (default: the one in user home)
upgrade *args:
    cargo run -p oc_basecamp --bin oc_upgrade -- {{ args }}

replay file *args:
    cargo run --bin oc_battle_gui -- replay {{ file }} {{ args }}

example-world1 *args:
    cargo run --bin oc_example --features debug -- world1 {{ args }}

example-minidblue *args:
    cargo run --bin oc_example -- minidblue {{ args }}

example-height *args:
    cargo run --bin oc_example --features debug -- height {{ args }}

example-projectiles-obstacles *args:
    cargo run --bin oc_example --features debug -- projectiles-obstacles {{ args }}

example-individual-shots *args:
    cargo run --bin oc_example --features debug -- individual-shots {{ args }}

example-regions *args:
    cargo run --bin oc_example --features debug -- regions {{ args }}

example-individual-behaviors *args:
    cargo run --bin oc_example --features debug -- individual-behaviors {{ args }}

example-visibilities *args:
    cargo run --bin oc_example --features debug -- visibilities {{ args }}

example-engaging *args:
    cargo run --bin oc_example --features debug -- engaging {{ args }}

example-mortars *args:
    cargo run --bin oc_example --features debug -- mortars {{ args }}

example-stress-gui-projectiles:
    cargo run --bin oc_example --features debug,perfs --release -- stress-projectiles

example-stress-server-projectiles:
    cargo run --bin oc_example --features perfs --release -- stress-projectiles-server

example-weapons *args:
    cargo run --bin oc_example --features debug -- weapons {{ args }}

example-world *args:
    cargo run --bin oc_example --features debug -- world {{ args }}

example-interiors *args:
    cargo run --bin oc_example --features debug -- interiors {{ args }}

example-stress *args:
    cargo run --bin oc_example --features debug --release -- stress {{ args }}

bench_all := "cargo bench --workspace --features oc_world_server/bench --bench '*'"
bench_release_home := justfile_directory() / "target/gungraun-release"

# Run all (Gungraun) benchmarks. Extra args go to cargo, e.g. `just bench-all -- 'shape::*'`
bench-all *args:
    {{ bench_all }} {{ args }}

# Check that every benchmark builds and runs, without touching the results of
# `bench-all`/`bench` (kept in target/gungraun) used for regression comparison
bench-check:
    {{ bench_all }} -- --home='{{ justfile_directory() }}/target/gungraun-check'

# Compare benchmarks of the working tree against the last release (or the given
# tag), flagging instructions count regressions over 5%. The release baseline
# is built once per tag (see `_bench-release-baseline`) and kept in
# target/gungraun-release. Extra args go to the Gungraun comparison run,
# e.g. `just bench-since-release v0.18.0 'shape::*'`
bench-since-release tag="" *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cd '{{ justfile_directory() }}'
    tag='{{ tag }}'
    tag="${tag:-$(git describe --tags --abbrev=0 --match 'v*')}"
    baseline="$(just _bench-release-baseline "$tag")"
    echo "Comparing working tree against $tag"
    {{ bench_all }} -- --home='{{ bench_release_home }}' --baseline="$baseline" --callgrind-limits='ir=5%' {{ args }}

# Compare benchmarks of two releases (default: the last release against the
# previous one), flagging instructions count regressions over 5%. Baselines are
# built once per tag (see `_bench-release-baseline`), then compared without
# rerunning. Extra args go to the Gungraun comparison run,
# e.g. `just bench-compare-releases v0.17.0 v0.18.0 'shape::*'`
bench-compare-releases old="" new="" *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cd '{{ justfile_directory() }}'
    new='{{ new }}'
    new="${new:-$(git describe --tags --abbrev=0 --match 'v*')}"
    old='{{ old }}'
    old="${old:-$(git describe --tags --abbrev=0 --match 'v*' "$new^")}"
    old_baseline="$(just _bench-release-baseline "$old")"
    new_baseline="$(just _bench-release-baseline "$new")"
    echo "Comparing $new against $old"
    # Run from the new release sources, so the benchmarks list matches its baseline
    just _bench-at-tag "$new" --home='{{ bench_release_home }}' --load-baseline="$new_baseline" \
      --baseline="$old_baseline" --callgrind-limits='ir=5%' {{ args }}

# Build (once) the Gungraun baseline of the given release tag in
# target/gungraun-release, and print its name (on stdout, logs go to stderr)
_bench-release-baseline tag:
    #!/usr/bin/env bash
    set -euo pipefail
    # Gungraun baseline names only allow [A-Za-z0-9_]
    tag='{{ tag }}'
    baseline="${tag//[^A-Za-z0-9_]/_}"
    marker='{{ bench_release_home }}'/.baseline-"$baseline"
    if [ ! -f "$marker" ]; then
        echo "Building $tag baseline" >&2
        just _bench-at-tag "$tag" --home='{{ bench_release_home }}' --save-baseline="$baseline" >&2
        touch "$marker"
    fi
    echo "$baseline"

# Run all benchmarks on the sources of the given tag, from a temporary git
# worktree (the checkout is not touched). Args go to Gungraun
_bench-at-tag tag *args:
    #!/usr/bin/env bash
    set -euo pipefail
    root='{{ justfile_directory() }}'
    tag='{{ tag }}'
    worktree="$root/target/bench-worktree-${tag//[^A-Za-z0-9_]/_}"
    git -C "$root" worktree remove --force "$worktree" 2>/dev/null || true
    git -C "$root" worktree add --quiet --detach "$worktree" "$tag"
    trap 'git -C "$root" worktree remove --force "$worktree"' EXIT
    # Shared target dir: dependencies are not rebuilt
    cd "$worktree" && CARGO_TARGET_DIR="$root/target" {{ bench_all }} -- {{ args }}

# Run one benchmark, e.g. `just bench oc_utils shape` or `just bench oc_world_server server -- --list`
bench package name *args:
    cargo bench -p {{ package }} --bench {{ name }} \
      {{ if package == "oc_world_server" { "--features bench" } else { "" } }} {{ args }}

test:
    cargo nextest run
    just test-revisions
    just test-migrations

# A world server hosts a battle in a relay room, two clients join it (one reconnects)
test-relay:
    cargo test -p oc_world_server --test relay -- --ignored

# Check versioned files (game.ron, world.ocws, records) fixtures: fails if a type changed without
# a new revision, or if a revision has no fixture
test-revisions:
    cargo test -p oc_game --lib versioning::fixtures
    cargo test -p oc_world --features tests --lib versioning::fixtures
    cargo test -p oc_replay --lib versioning::fixtures

# Run all versioned files tests (fixtures and migrations between revisions)
test-migrations:
    cargo test -p oc_game --lib versioning
    cargo test -p oc_world --features tests --lib versioning
    cargo test -p oc_replay --lib versioning

# speed: when not empty, run tests with OC_SPEED=100. jobs: number of tests run in parallel
test-e2e speed="" jobs="4":
    #!/usr/bin/env bash
    if [ -n "{{ speed }}" ]; then
        export OC_SPEED=100
    fi
    tests=(
        test-projectiles-obstacles-one-wall
        test-projectiles-obstacles-multiple-wall
        test-projectiles-obstacles-one-hill
        test-projectiles-obstacles-multiple-hill
        test-projectiles-obstacles-one-traverse-volumes
        test-projectiles-obstacles-one-start-inside-wall
        test-projectiles-obstacles-individual-shot-traverse-volume
        test-projectiles-obstacles-individual-shot-blocked-by-volume
        test-individual-shots-same-pixel
        test-individual-shots-in-volume
        test-individual-shots-different-tile
        test-individual-shots-above
        test-individual-shots-above-prone
        test-individual-shots-near-rotated-prone
        test-individual-behaviors-move-straight-ahead1
        test-individual-behaviors-move-straight-ahead-obstacle1
        test-individual-behaviors-move-straight-ahead2
        test-individual-behaviors-move-straight-ahead-obstacle2
        test-individual-behaviors-move-fast-straight-ahead1
        test-individual-behaviors-move-fast-straight-ahead-obstacle1
        test-individual-behaviors-move-fast-straight-ahead2
        test-individual-behaviors-move-fast-straight-ahead-obstacle2
        test-individual-behaviors-move-fast-straight-ahead-chicane1
        test-individual-behaviors-stunned
        test-individual-behaviors-throw-grenade
        test-individual-behaviors-throw-grenade-multiple
        test-individual-behaviors-throw-grenade-after-move
        test-individual-behaviors-throw-grenade-after-move-multiple
        test-individual-behaviors-throw-grenade-when-ennemy-near
        test-regions-projectile-move-out
        test-regions-projectile-move-in
        test-regions-individual-move-out
        test-regions-individual-move-in
        test-visibilities-direct
        test-visibilities-through
        test-visibilities-not-visible
        test-visibilities-hidden
        test-visibilities-discover
        test-visibilities-move-then-enemy-visible
        test-visibilities-altered-wall
        test-visibilities-ennemy-visible-after-shot
        test-visibilities-visibility-near-wall
        test-visibilities-visibility-near-wall2
        test-visibilities-lov-near-wall
        test-visibilities-lov-near-wall2
        test-engaging-direct
        test-engaging-direct2
        test-engaging-far-machine-gun
        test-engaging-hedge
        test-engaging-suppressed
        test-engaging-move-to-hiding
        test-engaging-move-to-hiding-then-discover
        test-engaging-engage-one-by-one
        test-engaging-suppress-fire
        test-engaging-engage-while-running
        test-engaging-engage-tank-with-anti-tank
        test-engaging-engage-tank-order-with-bazooka-team
        test-engaging-engage-lost-tank-with-bazooka-team
        test-engaging-mortar-team
        test-mortars-reload-from-assistant
        test-mortars-no-assistant-no-reload
        test-mortars-assistant-dies-mid-fire
        test-mortars-under-min-range
        test-mortars-impact-delay
        test-mortars-suppress-order-on-position
        test-mortars-engage-hidden-target
        test-mortars-auto-refused-near-friend
        test-mortars-suppress-ignores-friend-guard
        test-mortars-move-undeploys-and-resets-setup
        test-mortars-engage-moving-target
        test-mortars-grw34-reserve-assistant
        test-height-climb
        test-ai-trench-hold
        test-melee-kill
        test-vehicles-tank-move-forward
        test-vehicles-tank-move-rotation
        test-vehicles-tank-move-during-target
        test-vehicles-tank-target
        test-vehicles-tank-fire
        test-vehicles-tank-projectiles
        test-vehicles-tank-projectile-hit-object
        test-vehicles-tank-chassis-visible
        test-vehicles-tank-lov
        test-vehicles-tank-crew-stunned-by-explosion
        test-vehicles-tank-crew-killed-by-explosion
        test-vehicles-tank-crew-stunned-by-tank
        test-vehicles-tank-crew-killed-by-tank
        test-vehicles-tank-crew-spared-by-near-explosion
        test-vehicles-tank-near-hidden-enemy
        test-vehicles-soldier-near-hidden-enemy
        test-vehicles2-tank-vs-tank
        test-vehicles2-tank-vs-tank-far
        test-vehicles2-tank-gun-on-infantry
        test-vehicles2-tank-he-on-infantry
        test-vehicles2-tank-gun-empties-then-cannon
        test-vehicles2-tank-vs-tank-and-infantry
        test-vehicles2-tank-gun-suppress
        test-vehicles2-tank-gun-moving
        test-vehicles2-tank-destroyed-in-many-rounds
        test-vehicles2-tank-destroyed-by-rear
        test-interiors-enter
        test-interiors-out
        test-interiors-outside-explosion-protected
        test-interiors-outside-explosion-not-protected
        test-interiors-on-the-top-explosion-protected
        test-interiors-on-the-top-explosion-not-protected-because-broken
        test-interiors-on-the-top-explosion-not-protected
        test-interiors-near-explosion-protected-in-bunker
        test-interiors-trench-outside-explosion-protected
        test-interiors-trench-inside-explosion-not-protected
        test-interiors-enter-upper-floor
        test-interiors-exit-upper-floor
        test-interiors-deployed-upper-floor
        test-interiors-single-floor-unchanged
        test-interiors-upper-floor-sees-over-wall
        test-interiors-ground-sees-not-over-wall
        test-interiors-tall-building-blocks-sight
        test-interiors-destroyed-floor-falls-to-ground
        test-interiors-upper-floor-occupant-shoots-down
        test-interiors-upper-floor-occupant-can-be-shot
        test-world-support
        test-world-end-time
        test-world-end-morale
        test-world-explosion-alter-wall
        test-world-smoke-grenade
        test-world-persist
        test-world-bullet-collide-wreck
        test-world-wreck-lov
        test-world-explosion-tile-save
        test-basecamp-battle-test1
        test-basecamp-battle-finished
        test-basecamp-multiplayer
    )
    logs=$(mktemp -d)
    trap 'rm -rf "$logs"' EXIT
    run() {
        just "$1" >"$logs/$1.log" 2>&1
        status=$?
        # Rarely (~1/2000 launches, under parallel load), the game fails to connect to the X server
        # before anything starts: infrastructure failure, not a test one, so retry once
        if [ $status -ne 0 ] && grep -q XOpenDisplayFailed "$logs/$1.log"; then
            echo "🔁 $1 (X display connection failed, retried)"
            just "$1" >"$logs/$1.log" 2>&1
            status=$?
        fi
        if [ $status -eq 0 ]; then
            echo "✅ $1"
        else
            echo "❌ $1"
            cat "$logs/$1.log"
            return 1
        fi
    }
    export -f run
    export logs
    # Build once, so parallel runs below don't compete on cargo build lock
    cargo build --bins --features test || exit 1
    # Not run in parallel with the others: it builds target/debug/oc_world_server with other
    # features than build-basecamp-e2e, which basecamp tests need
    run test-relay
    relay=$?
    just build-basecamp-e2e || exit 1
    printf '%s\n' "${tests[@]}" | xargs -P {{ jobs }} -I{} bash -c 'run {}' && exit $relay

# Same as test-e2e, but windows are rendered in a virtual X server (Xvfb), so not shown.
# WAYLAND_DISPLAY is removed to force X11 (Xvfb) instead of the Wayland session.
# Hardware GPU drivers can't present on Xvfb (no DRI3), so force Vulkan with Mesa software driver (lavapipe)
test-e2e-headless speed="" jobs="4":
    env -u WAYLAND_DISPLAY WGPU_BACKEND=vulkan VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json \
      xvfb-run -a just test-e2e "{{ speed }}" {{ jobs }}

test-projectiles-obstacles-one-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles one-against-wall --test

test-projectiles-obstacles-multiple-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles multiple-against-wall --test

test-projectiles-obstacles-one-hill:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles one-against-hill --test

test-projectiles-obstacles-multiple-hill:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles multiple-against-hill --test

test-projectiles-obstacles-one-traverse-volumes:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles one-traverse-volumes --test

test-projectiles-obstacles-one-start-inside-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles one-start-inside-wall --test

test-projectiles-obstacles-individual-shot-traverse-volume:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles individual-shot-traverse-volume --test

test-projectiles-obstacles-individual-shot-blocked-by-volume:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- projectiles-obstacles individual-shot-blocked-by-volume --test

test-individual-shots-same-pixel:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots same-pixel --test

test-individual-shots-in-volume:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots in-volume --test

test-individual-shots-different-tile:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots different-tile --test

test-individual-shots-above:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots above --test

test-individual-shots-above-prone:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots above-prone --test

test-individual-shots-near-rotated-prone:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-shots near-rotated-prone --test

test-individual-behaviors-move-straight-ahead1:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-straight-ahead --test --individual-count 1

test-individual-behaviors-move-straight-ahead-obstacle1:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-straight-ahead-obstacle --test --individual-count 1

test-individual-behaviors-move-straight-ahead2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-straight-ahead --test --individual-count 2

test-individual-behaviors-move-straight-ahead-obstacle2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-straight-ahead-obstacle --test --individual-count 2

test-individual-behaviors-move-fast-straight-ahead1:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-fast-straight-ahead --test --individual-count 1

test-individual-behaviors-move-fast-straight-ahead-obstacle1:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-fast-straight-ahead-obstacle --test --individual-count 1

test-individual-behaviors-move-fast-straight-ahead2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-fast-straight-ahead --test --individual-count 2

test-individual-behaviors-move-fast-straight-ahead-obstacle2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-fast-straight-ahead-obstacle --test --individual-count 2

test-individual-behaviors-move-fast-straight-ahead-chicane1:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors move-fast-straight-ahead-chicane --test --individual-count 1

test-individual-behaviors-stunned:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors stunned --test --individual-count 1

test-individual-behaviors-throw-grenade:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors throw-grenade --individual-count 1 --grenade-count 1 --test

test-individual-behaviors-throw-grenade-multiple:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors throw-grenade --individual-count 2 --grenade-count 2 --test

test-individual-behaviors-throw-grenade-after-move:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors throw-grenade-after-move --individual-count 1 --grenade-count 1 --test

test-individual-behaviors-throw-grenade-after-move-multiple:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors throw-grenade-after-move --individual-count 2 --grenade-count 2 --test

test-individual-behaviors-throw-grenade-when-ennemy-near:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- individual-behaviors throw-grenade-when-ennemy-near --individual-count 1 --grenade-count 1 --test

test-regions-projectile-move-out:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- regions projectile-move-out --test

test-regions-projectile-move-in:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- regions projectile-move-in --test

test-regions-individual-move-out:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- regions individual-move-out --test

test-regions-individual-move-in:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- regions individual-move-in --test

test-visibilities-direct:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities direct --test

test-visibilities-through:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities through --test

test-visibilities-not-visible:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities not-visible --test

test-visibilities-hidden:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities hidden --test

test-visibilities-discover:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities discover --test

test-visibilities-move-then-enemy-visible:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities move-then-enemy-visible --test

test-visibilities-altered-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities altered-wall --test

test-visibilities-ennemy-visible-after-shot:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities ennemy-visible-after-shot --test

test-visibilities-visibility-near-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities visibility-near-wall --test

test-visibilities-visibility-near-wall2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities visibility-near-wall2 --test

test-visibilities-lov-near-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities lov-near-wall --test

test-visibilities-lov-near-wall2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- visibilities lov-near-wall2 --test

test-engaging-direct:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging direct --test

test-engaging-direct2:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging direct2 --test

test-engaging-far-machine-gun:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging far-machine-gun --test

test-engaging-hedge:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging hedge --test

test-engaging-suppressed:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging suppressed --test

test-engaging-move-to-hiding:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging move-to-hiding --test

test-engaging-move-to-hiding-then-discover:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging move-to-hiding-then-discover --test

test-engaging-engage-one-by-one:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging engage-one-by-one --test

test-engaging-suppress-fire:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging suppress-fire --test

test-engaging-engage-while-running:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging engage-while-running --test

test-engaging-engage-tank-with-anti-tank:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging engage-tank-with-anti-tank --test

test-engaging-engage-tank-order-with-bazooka-team:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging engage-tank-order-with-bazooka-team --test

test-engaging-engage-lost-tank-with-bazooka-team:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging engage-lost-tank-with-bazooka-team --test

test-engaging-mortar-team:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- engaging mortar-team --test

test-mortars-reload-from-assistant:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars reload-from-assistant --test

test-mortars-no-assistant-no-reload:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars no-assistant-no-reload --test

test-mortars-assistant-dies-mid-fire:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars assistant-dies-mid-fire --test

test-mortars-under-min-range:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars under-min-range --test

test-mortars-impact-delay:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars impact-delay --test

test-mortars-suppress-order-on-position:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars suppress-order-on-position --test

test-mortars-engage-hidden-target:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars engage-hidden-target --test

test-mortars-auto-refused-near-friend:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars auto-refused-near-friend --test

test-mortars-suppress-ignores-friend-guard:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars suppress-ignores-friend-guard --test

test-mortars-move-undeploys-and-resets-setup:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars move-undeploys-and-resets-setup --test

test-mortars-engage-moving-target:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars engage-moving-target --test

test-mortars-grw34-reserve-assistant:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- mortars grw34-reserve-assistant --test

test-ai-trench-hold:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- ai-trench --test

test-melee-kill:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- melee --test

test-height-climb:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- height climb --test

test-vehicles-tank-move-forward:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-move-forward --test

test-vehicles-tank-move-rotation:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-move-rotation --test

test-vehicles-tank-move-during-target:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-move-during-target --test

test-vehicles-tank-target:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-target --test

test-vehicles-tank-fire:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-fire --test

test-vehicles-tank-projectiles:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-projectiles --test

test-vehicles-tank-projectile-hit-object:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-projectile-hit-object --test

test-vehicles-tank-chassis-visible:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-chassis-visible --test

test-vehicles-tank-lov:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-lov --test

test-vehicles-tank-crew-stunned-by-explosion:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-crew-stunned-by-explosion --test

test-vehicles-tank-crew-killed-by-explosion:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-crew-killed-by-explosion --test

test-vehicles-tank-crew-stunned-by-tank:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-crew-stunned-by-tank --test

test-vehicles-tank-crew-killed-by-tank:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-crew-killed-by-tank --test

test-vehicles-tank-crew-spared-by-near-explosion:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-crew-spared-by-near-explosion --test

test-vehicles-tank-near-hidden-enemy:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles tank-near-hidden-enemy --test

test-vehicles-soldier-near-hidden-enemy:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles soldier-near-hidden-enemy --test

test-vehicles2-tank-vs-tank:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-vs-tank --test

test-vehicles2-tank-vs-tank-far:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-vs-tank-far --test

test-vehicles2-tank-gun-on-infantry:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-gun-on-infantry --test

test-vehicles2-tank-he-on-infantry:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-he-on-infantry --test

test-vehicles2-tank-gun-empties-then-cannon:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-gun-empties-then-cannon --test

test-vehicles2-tank-vs-tank-and-infantry:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-vs-tank-and-infantry --test

test-vehicles2-tank-gun-suppress:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-gun-suppress --test

test-vehicles2-tank-gun-moving:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-gun-moving --test

test-vehicles2-tank-destroyed-in-many-rounds:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-destroyed-in-many-rounds --test

test-vehicles2-tank-destroyed-by-rear:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- vehicles2 tank-destroyed-by-rear --test

test-interiors-enter:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors enter --test

test-interiors-out:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors out --test

test-interiors-outside-explosion-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors outside-explosion-protected --test

test-interiors-outside-explosion-not-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors outside-explosion-not-protected --test

test-interiors-on-the-top-explosion-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors on-the-top-explosion-protected --test

test-interiors-on-the-top-explosion-not-protected-because-broken:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors on-the-top-explosion-not-protected-because-broken --test

test-interiors-on-the-top-explosion-not-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors on-the-top-explosion-not-protected --test

test-interiors-near-explosion-protected-in-bunker:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors near-explosion-protected-in-bunker --test

test-interiors-trench-outside-explosion-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors trench-outside-explosion-protected --test

test-interiors-trench-inside-explosion-not-protected:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors trench-inside-explosion-not-protected --test

test-interiors-enter-upper-floor:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors enter-upper-floor --test

test-interiors-exit-upper-floor:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors exit-upper-floor --test

test-interiors-deployed-upper-floor:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors deployed-upper-floor --test

test-interiors-single-floor-unchanged:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors single-floor-unchanged --test

test-interiors-upper-floor-sees-over-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors upper-floor-sees-over-wall --test

test-interiors-ground-sees-not-over-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors ground-sees-not-over-wall --test

test-interiors-tall-building-blocks-sight:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors tall-building-blocks-sight --test

test-interiors-destroyed-floor-falls-to-ground:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors destroyed-floor-falls-to-ground --test

test-interiors-upper-floor-occupant-shoots-down:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors upper-floor-occupant-shoots-down --test

test-interiors-upper-floor-occupant-can-be-shot:
    RUST_LOG=ERROR cargo run --bin oc_example --features test,debug -- interiors upper-floor-occupant-can-be-shot --test

test-world-support:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world support --test

test-world-end-time:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world end-time --test

test-world-end-morale:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world end-morale --test

test-world-explosion-alter-wall:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world explosion-alter-wall --test

test-world-smoke-grenade:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world smoke-grenade --test

test-world-persist:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world world-persist --test

test-world-bullet-collide-wreck:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world bullet-collide-wreck --test

test-world-wreck-lov:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world wreck-lov --test

test-world-explosion-tile-save:
    RUST_LOG=ERROR cargo run --bin oc_example --features test -- world explosion-tile-save --test

# Basecamp starts the battle gui found next to its executable (target/release)
build-for-basecamp:
    cargo build --release -p oc_basecamp -p oc_battle_gui -p oc_world_server --no-default-features
build-for-basecamp-dev:
    cargo build -p oc_basecamp -p oc_battle_gui -p oc_world_server --no-default-features
build-for-basecamp-dev-debug:
    cargo build -p oc_basecamp -p oc_battle_gui -p oc_world_server --features debug --no-default-features

# Debug basecamp starts the debug battle gui and world server (target/debug)
build-for-basecamp-debug:
    cargo build -p oc_battle_gui -p oc_world_server --features debug
    cargo build -p oc_basecamp --features debug

build-basecamp-e2e:
    cargo build -p oc_battle_gui -p oc_world_server --features debug
    cargo test -p oc_basecamp --features e2e --test battle --test multiplayer --no-run

test-basecamp-battle-test1: build-basecamp-e2e
    RUST_LOG=ERROR cargo test -p oc_basecamp --features e2e --test battle -- --skip solo_battle_test1_all_flags_owned_is_finished

test-basecamp-battle-finished: build-basecamp-e2e
    RUST_LOG=ERROR cargo test -p oc_basecamp --features e2e --test battle -- --exact solo_battle_test1_all_flags_owned_is_finished

# A basecamp hosts a local game, another one joins it, they play a battle
test-basecamp-multiplayer: build-basecamp-e2e
    RUST_LOG=ERROR cargo test -p oc_basecamp --features e2e --test multiplayer

# Increment revision of map(s) found recursively in given folder (ex: ./maps or ./maps/dieppe)
bump-map folder:
    cargo run --bin bump_version -- map {{ folder }}

# Increment version of mod(s) found recursively in given folder (ex: ./mods or ./mods/std1)
bump-mod folder:
    cargo run --bin bump_version -- mod {{ folder }}

test-all:
    just test
    just bench-all
    just test-e2e-headless fast

release level *args:
    # Dry-run first to fail early (dirty tree, wrong branch...) before the long tests
    cargo release "{{ level }}" {{ args }}
    just test-all
    cargo release "{{ level }}" --execute --no-confirm {{ args }}

list:
    just --list

oc_version := `grep -m1 '^version' Cargo.toml | cut -d'"' -f2`

build-docker-relay:
    docker build -f docker/Dockerfile.relay -t oc_relay:{{ oc_version }} -t oc_relay:latest .

build-docker-metrics:
    docker build -f docker/Dockerfile.metrics -t oc_metrics:{{ oc_version }} -t oc_metrics:latest .

# Build the relay image, tag it with the version and latest, and push both to Docker Hub
push-docker-relay: build-docker-relay
    docker tag oc_relay:{{ oc_version }} buxx/oc_relay:{{ oc_version }}
    docker tag oc_relay:latest buxx/oc_relay:latest
    docker push buxx/oc_relay:{{ oc_version }}
    docker push buxx/oc_relay:latest

# Build the metrics image, tag it with the version and latest, and push both to Docker Hub
push-docker-metrics: build-docker-metrics
    docker tag oc_metrics:{{ oc_version }} buxx/oc_metrics:{{ oc_version }}
    docker tag oc_metrics:latest buxx/oc_metrics:latest
    docker push buxx/oc_metrics:{{ oc_version }}
    docker push buxx/oc_metrics:latest
