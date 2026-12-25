#!/bin/bash
# macos.yml's job "frontend, host agent + sandbox", the macOS frontend's
# (docs/macos-frontend.md): the engine host as a launchd agent, the Mach
# service through which the sandboxed input method reaches it, what that
# sandbox lets a program of tsubame reach, the bundle installed and typed
# through, the installer packages, the testers' package and the release's
# build and signing with stand-ins (on one runner,
# TSUBAME_MACOS_PACKAGE_RUNNER: macOS 15, as release.yml builds a release,
# or macOS 26 in a run of the macOS 26 jobs alone).
# scripts/macos-ci/lib.sh says how this is run.
#
# TSUBAME_MACOS_RUNNER: macos-15 or macos-26, the runner the job asked for.
# TSUBAME_MACOS_PACKAGE_RUNNER: the one of them that makes the testers'
# package (macos.yml says which).
# TSUBAME_TERMINAL_ROUNDS: rounds of typing into Terminal after the usual
# one (ci-typing.sh).
# TSUBAME_BUILT_ON: who built the testers' package, for its BUILD-INFO.txt.
. "$(dirname "$0")/lib.sh"

STEPS='
toolchain     success              -  -   Install the pinned toolchain
fetch-llama   success              -  -   Fetch pinned llama.cpp
fetch-model   success              -  -   Fetch the pinned model
session       success              -  -   The runner'"'"'s login session
build         success              -  -   Build
client-values failure-too          -  -   Tests of the values applications give the input method
mach-service  success              -  -   Tests of the Mach service
host-sandbox  failure-too          -  -   The host'"'"'s sandbox, tried from inside
launchd       failure-too          -  -   Tests of the host as a launchd agent
sandbox       failure-too          -  -   The input method'"'"'s sandbox
agent-plist   failure-too          -  -   The agent'"'"'s property list
bundle        failure-too          -  -   The input method'"'"'s bundle
typing        after:bundle         12 gui Installing it and typing through it
inference     after:bundle         5  gui The inference process of the installed bundle
worker        failure-too          -  gui The inference sandbox, tried from inside
cost          after:bundle         10 -   What the neural lane costs
no-ip         after:bundle         5  -   The host with IP networking refused
updater       after:bundle         10 gui The updater, against a local server
pkg           after:bundle         10 -   The installer package
package       package-after:bundle -  -   The package for trying it by hand
release-build after:package        -  -   The release build, with a stand-in Team ID
release-sign  after:package        -  trust The release signing, with stand-in identities
'

step_toolchain() {
  scripts/ci-install-rust.sh
}

# The neural lane in the bundle: the pinned llama.cpp and model, as in the
# neural job, checked against their SHA-256 by the scripts after a restore
# from a cache (macos.yml). The build is the bundle's own (build-bundle.sh:
# every Apple silicon processor, macOS 15), cached apart from that job's.
step_fetch_llama() {
  scripts/fetch-llama.sh
}

step_fetch_model() {
  scripts/fetch-model.sh
}

# The launchd agent runs in the user's graphical login session ("gui"
# domain); the tests below load jobs there. What the runner's own session
# is, for reading their results.
step_session() {
  sw_vers
  uname -m
  id
  echo "launchd manager of this process: $(launchctl managername)"
  xcodebuild -version
  xcrun --show-sdk-version
  swift --version
  # Only these lines: the domain's description also holds its environment,
  # which has no place in a public log.
  launchctl print "gui/$(id -u)" \
    | grep -E '^[^[:space:]]|^[[:space:]]*(type|creator|session|security context|uid|asid) ' \
    || echo "no GUI domain for this user"
}

step_build() {
  cargo build --release --locked -p tsubame-cli -p tsubame-host
  cargo build --release --locked -p tsubame-ipc --example sandbox-probe
  target/release/tsubame dict build \
    --mozc crates/tsubame-core/tests/fixtures/mozc-mini --output target/mini.dic
}

# What the input method makes of what an application says about its text
# (ranges, lengths, where a line is), whether a key is still on its way to
# it, which keys it gives back get a line in the log, whose composition it
# is when an application says late that it was left, how it finds the
# settings app in its bundle, and how it reads the core's replies (the
# labels of the candidate list's block of character forms): Swift alone,
# without the Rust core or a window.
step_client_values() {
  swiftc -O -swift-version 5 -warnings-as-errors \
    crates/tsubame-imk/swift/ClientValues.swift crates/tsubame-imk/swift/Log.swift \
    crates/tsubame-imk/swift/KeysOnTheirWay.swift crates/tsubame-imk/swift/KeyTime.swift \
    crates/tsubame-imk/swift/KeysGivenBack.swift crates/tsubame-imk/swift/ClientInUse.swift \
    crates/tsubame-imk/swift/SettingsApp.swift crates/tsubame-imk/swift/Reply.swift \
    crates/tsubame-imk/swift-tests/main.swift -o target/client-values-tests
  target/client-values-tests
}

step_mach_service() {
  cargo test --release --locked -p tsubame-ipc --lib transport::unix::service -- --nocapture
  cargo test --release --locked -p tsubame-ipc --lib transport::unix::inference -- --nocapture
  cargo test --release --locked -p tsubame-ipc --test service_macos -- --nocapture
}

# The host's own sandbox: refused IP networking, to the loopback
# interface included, while Unix sockets and files still work. The kernel's
# answers from outside (check-inference.sh) name no address, so they cannot
# show it.
step_host_sandbox() {
  cargo test --release --locked -p tsubame-ipc --test confine_macos -- --nocapture
}

# Loads a launchd job of its own into the runner user's GUI domain.
step_launchd() {
  export TSUBAME_TEST_LAUNCHD=1
  cargo test --release --locked -p tsubame-host --lib bundle
  cargo test --release --locked -p tsubame-host --test launchd -- --nocapture
}

step_sandbox() {
  packaging/macos/check-sandbox.sh target/release/tsubame-host \
    target/release/examples/sandbox-probe target/mini.dic
}

step_agent_plist() {
  packaging/macos/agent.sh plist \
    "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" > agent.plist
  plutil -lint agent.plist
  cat agent.plist
}

# The input method: the Swift layer over the Rust core, with the host, the
# inference program and the model, and the test dictionary, signed ad hoc.
step_bundle() {
  start=$SECONDS
  packaging/macos/build-bundle.sh target/bundle --dict target/mini.dic \
    --model data/models/zenz-v3.2-small.gguf
  echo "built in $((SECONDS - start)) s"
  # Unsigned, as a release's comes from the release workflow: the installer
  # package step compares packages made from both.
  rm -rf target/bundle-unsigned
  ditto target/bundle/tsubame.app target/bundle-unsigned/tsubame.app
  packaging/macos/sign-bundle.sh target/bundle/tsubame.app
  codesign --display --entitlements - target/bundle/tsubame.app
  # What the two ends of the Mach service require of each other's
  # signature, and proof that this development build, signed ad hoc, cannot
  # pass as a release (0000000000 stands for a team).
  target/bundle/tsubame.app/Contents/MacOS/tsubame-host signing
  if packaging/macos/check-release.sh target/bundle/tsubame.app 0000000000 \
    > target/check-release-dev.txt 2>&1; then
    cat target/check-release-dev.txt
    echo "a development build passed check-release.sh"
    exit 1
  fi
  cat target/check-release-dev.txt
  # Among the reasons, that its programs were built for no team
  # (build-release.sh relies on these lines being absent for a team build).
  grep -F "the host was not built for team 0000000000" target/check-release-dev.txt
  grep -F "the input method was not built for team 0000000000" target/check-release-dev.txt
  grep -F "the settings app was not built for team 0000000000" target/check-release-dev.txt
  grep -F "the updater was not built for team 0000000000" target/check-release-dev.txt
  find target/bundle/tsubame.app -type f | sort
  # The contract's counterpart of the PE import check: what each program
  # links and imports, compared with otool and nm.
  python3 -I scripts/check-macho-imports.py --cross-check --minos 15.0 \
    target/bundle/tsubame.app
  du -sh target/bundle/tsubame.app
  ls -l target/bundle/tsubame.app/Contents/MacOS
  ls -lR target/bundle/tsubame.app/Contents/XPCServices
  # As a tar file: an artifact keeps neither modes nor links. The model is
  # left out: it is the pinned file, and 74 MB.
  mkdir -p target/evidence
  tar -czf target/evidence/tsubame-app.tar.gz --exclude '*.gguf' \
    -C target/bundle tsubame.app
}

# The end-to-end test: the bundle installed for the runner's user, enabled
# and selected, and typed through in TextEdit, a test window of its own
# (marked text, the candidate window, 英数 and かな), Terminal, Safari and
# Chrome (docs/macos-frontend.md, "What CI checks"; what it cannot check is
# listed there too). Each application's part has a limit of its own; the
# step's keeps the job's time for the evidence and the package (a step over
# its limit fails, and the steps after it still run).
step_typing() {
  export TSUBAME_TERMINAL_ROUNDS=${TSUBAME_TERMINAL_ROUNDS:-0}
  export TSUBAME_CLI=$PWD/target/release/tsubame
  packaging/macos/ci-typing.sh target/bundle/tsubame.app target/evidence
}

# The inference process the installed host started, asked about from
# outside: its sandbox, beside the host's (which leaves it files and Unix
# sockets) and the input method's (App Sandbox).
step_inference() {
  packaging/macos/check-inference.sh target/evidence
}

# What the inference program's sandbox does when a process tries: the
# worker probe reads, writes, connects, listens, starts a program, looks up
# Mach services (the installed agent's included) after the lockdown that
# tsubame-infer applies before it reads anything, and once without it; a
# worker that takes ever more memory is ended by the host
# (docs/ipc-security.md). After the typing test, while the agent it
# installed still serves its Mach service.
step_worker() {
  . packaging/macos/ids.sh
  TSUBAME_TEST_HOST_SERVICE=$TSUBAME_HOST_LABEL \
    cargo test --release --locked -p tsubame-ipc --test worker -- --nocapture
}

# What the lane costs, with the bundle's own programs: the host's start-up
# (with the inference program, the bundle's XPC service, which launchd
# starts for it), the memory of both processes, a key to its verified
# result, and keys while the model is busy (none, or two busy threads
# beside it). The installed agent is stopped first.
step_cost() {
  packaging/macos/agent.sh uninstall
  cat > target/mini.json << 'ITEMS'
[{"index": "1", "context_text": "", "input": "ネコガサカナヲタベル",
  "expected_output": ["猫が魚を食べる"]},
 {"index": "2", "context_text": "", "input": "ニホンゴヲベンキョウスル",
  "expected_output": ["日本語を勉強する"]}]
ITEMS
  macos=target/bundle/tsubame.app/Contents/MacOS
  target/release/tsubame bench typing --dict target/mini.dic --data target/mini.json \
    --through-host --host "$macos/tsubame-host" \
    --model target/bundle/tsubame.app/Contents/Resources/models/zenz-v3.2-small.gguf \
    --paced-items 2 --starts 2 --loads 0,2 | tee target/evidence/neural-cost.txt
  {
    echo "### The neural lane with the bundle's programs ($TSUBAME_MACOS_RUNNER; shared CI runner, CPU only)"
    echo '```'
    cat target/evidence/neural-cost.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
}

# The import check cannot tell a TCP socket from the Unix sockets the host
# uses. Here the bundle's host runs under a Seatbelt profile that refuses
# IP networking, and the typing benchmark types through it; macOS logs each
# refusal, and there must be none. The host's own sandbox refuses the same;
# the host cannot apply it inside this one: it says so, and runs. Without
# the lane: the inference process is launchd's, not the host's, and in a
# sandbox that refuses every socket. The control: the same profile refuses
# a connection to a listener on the loopback interface.
step_no_ip() {
  macos=$PWD/target/bundle/tsubame.app/Contents/MacOS
  profile=$PWD/target/no-ip.sb
  printf '%s\n' '(version 1)' '(allow default)' '(deny network-outbound (remote ip))' \
    '(deny network-inbound (local ip))' '(deny network-bind (local ip))' > "$profile"
  python3 -I -c 'import socket, time
s = socket.socket(); s.bind(("127.0.0.1", 0)); s.listen()
print(s.getsockname()[1], flush=True); time.sleep(60)' > target/port.txt &
  listener=$!
  sleep 1
  port=$(cat target/port.txt)
  nc -z -G 2 127.0.0.1 "$port" && echo "outside the profile: connected to the listener"
  if sandbox-exec -f "$profile" nc -z -G 2 127.0.0.1 "$port"; then
    echo "inside the profile: connected, so it refuses nothing"
    exit 1
  fi
  echo "inside the profile: refused"
  kill "$listener"
  printf '#!/bin/sh\nexec sandbox-exec -f "%s" "%s" "$@"\n' "$profile" "$macos/tsubame-host" \
    > target/host-without-ip
  chmod +x target/host-without-ip
  began=$(date '+%Y-%m-%d %H:%M:%S')
  target/release/tsubame bench typing --dict target/mini.dic --data target/mini.json \
    --through-host --live --no-lane --host target/host-without-ip --paced-items 2 \
    | tail -n 12
  sleep 2
  log show --start "$began" --style compact --predicate 'eventMessage CONTAINS "deny(1) network"' \
    > target/evidence/network-refusals.txt 2> /dev/null || true
  refused=$(grep -c 'tsubame-host' target/evidence/network-refusals.txt || true)
  echo "IP networking refused to the host while it was typed through: $refused times"
  [ "$refused" -eq 0 ]
}

# The updater (docs/updater.md, "macOS"), end to end, never against the
# real releases: a test build of the same program (build-update-test.sh)
# against a local server with a release made here, every check's refusal,
# the package opened in Installer, the user's switch (ci-update.sh).
step_updater() {
  packaging/macos/build-update-test.sh target/update-test/tsubame-update-test
  python3 -I scripts/check-macho-imports.py target/bundle/tsubame.app/Contents/MacOS/tsubame-update
  packaging/macos/ci-update.sh target/update-test/tsubame-update-test target/evidence/updater
}

# The installer package and the uninstaller package
# (docs/macos-installer.md), made from the bundle typed through above and
# installed by macOS's installer: over install.sh's copy and a per-user
# one, then where only a per-user copy is; each time removed again by the
# uninstaller. Also the release's check that a package made around the
# signed bundle is the one made from the unsigned bundle but for the
# signatures (compare-pkg.py).
step_pkg() {
  packaging/macos/ci-pkg.sh target/bundle/tsubame.app target/evidence \
    target/bundle-unsigned/tsubame.app
}

# The scripts of a package find each other, and the bundle, beside
# themselves ("$here/<name>"): fails if one of those files is missing.
package_complete() {
  local name missing=0
  for name in $(grep -ohE '[$]here/[A-Za-z0-9._-]+' "$1"/*.sh | sed 's|^.*/||' | sort -u); do
    if [ ! -e "$1/$name" ]; then
      echo "the package's scripts use $name, which is not in it" >&2
      missing=1
    fi
  done
  return "$missing"
}

# What a person installs by hand (docs/macos-testing.md): the bundle tested
# above, with the real dictionary in place of the test one, and the scripts
# that install and remove it. From one runner (TSUBAME_MACOS_PACKAGE_RUNNER):
# macOS 15 with its Xcode, as release.yml builds a release, or macOS 26 in a
# run of the macOS 26 jobs alone. The data is pinned by commit and checksum
# inside fetch-data.sh, which checks a copy restored from a cache
# (macos.yml) again. Without the evaluation data, which nothing here reads:
# a release must not wait for its servers.
step_package() {
  commit=$(git rev-parse HEAD)
  scripts/fetch-data.sh --no-ajimee --no-knbc data
  target/release/tsubame dict build --mozc data/mozc \
    --postal data/postal/utf_ken_all.csv --output data/tsubame.dic
  target/release/tsubame dict info data/tsubame.dic --verify
  out=target/package/tsubame-macos
  rm -rf target/package
  mkdir -p "$out/licenses" "$out/docs"
  cp -R target/bundle/tsubame.app "$out/"
  cp data/tsubame.dic "$out/tsubame.app/Contents/Resources/tsubame.dic"
  packaging/macos/sign-bundle.sh "$out/tsubame.app"
  cp packaging/macos/install.sh packaging/macos/uninstall.sh \
    packaging/macos/agent.sh packaging/macos/agent-plist.sh \
    packaging/macos/ids.sh "$out/"
  package_complete "$out"
  # The dictionary is compiled from Mozc's data and Japan Post's postal
  # codes: their notices travel with it, as in the Windows package.
  cp LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES "$out/licenses/"
  cp data/mozc/LICENSE "$out/licenses/MOZC-LICENSE.txt"
  cp data/mozc/README.txt "$out/licenses/MOZC-DICTIONARY-README.txt"
  cp docs/macos-testing.md docs/macos-frontend.md "$out/docs/"
  {
    echo "commit $commit"
    echo "workflow run $GITHUB_RUN_ID"
    echo "built by ${TSUBAME_BUILT_ON:-GitHub Actions on a hosted runner} ($(sw_vers -productName) $(sw_vers -productVersion), Xcode $(xcodebuild -version | sed -n '1s/^Xcode //p')); signed ad hoc"
    echo "a development build (no Team ID built in): not a release"
    echo "postal codes: Japan Post's edition of $(cat data/postal/edition.txt)"
  } > "$out/BUILD-INFO.txt"
  python3 -I scripts/check-macho-imports.py --minos 15.0 "$out"
  # As a tar file: an artifact keeps neither modes nor links.
  tar -czf target/package/tsubame-macos.tar.gz -C target/package tsubame-macos
  ls -l target/package/tsubame-macos.tar.gz
  # What a tester compares a download with, when the run made no attestation
  # (docs/macos-testing.md, "Get the build").
  sum=$(shasum -a 256 target/package/tsubame-macos.tar.gz | cut -d ' ' -f 1)
  {
    echo "### The package for trying it by hand"
    echo "\`tsubame-macos.tar.gz\`, a development build signed ad hoc, from commit \`$commit\`"
    echo ""
    echo "SHA-256: \`$sum\`"
  } >> "$GITHUB_STEP_SUMMARY"
}

# What the release workflow builds (build-release.sh, docs/release.md), with
# a stand-in Team ID: the bundle built for a team, with the licences,
# unsigned, as a tar file and in both packages. Kept nowhere: no Developer
# ID signs it, and its programs accept only each other's team signatures.
# sign-bundle.sh must refuse to sign it ad hoc. Its host must keep to an
# installed bundle and take no dictionary or data folder from whoever
# starts it (check-release-host.sh; it copies the bundle into a folder under
# /Library with sudo for that, and removes it). Last, because it builds the
# programs again for the team.
step_release_build() {
  packaging/macos/build-release.sh target/release-try --team 0000000000 --data data
  app=target/release-try/bundle/tsubame.app
  if packaging/macos/sign-bundle.sh "$app"; then
    echo "sign-bundle.sh signed a team build ad hoc"
    exit 1
  fi
  pkgutil --payload-files target/release-try/out/tsubame-*-macos-arm64-unsigned.pkg |
    grep -F 'tsubame.app/Contents/Resources/licenses/THIRD_PARTY_NOTICES'
  cat "$app/Contents/Resources/BUILD-INFO.txt"
  # What the release's host takes from whoever starts it, and where it
  # serves from.
  packaging/macos/check-release-host.sh "$app" target/release-try/check-host
}

# The release's signing (scripts/release-sign-macos.sh, as macos-sign runs
# it) on those files, with self-signed stand-ins for the team's Developer ID
# identities in a keychain of the job's own, as the .p12 comes to it, in
# both layouts release-keychain-macos.sh takes: one .p12 with both
# identities, the keychain alone; one .p12 for each that also brings Apple's
# intermediate certificate, as an openssl re-export does, the keychain alone
# (the script must find the intermediate in the job keychain and not import
# it again: an import of a certificate the keychain holds fails with
# "already exists"); then one .p12 for each without it. All must give the
# same two identities, and the signing is done with them: the bundle signed
# inside out and checked, the installer package made again and compared,
# both packages signed. An installer .p12 without its password is refused
# first. Apple accepts no stand-in, so nothing is notarized here. Last, the
# macOS update manifest for the signed package, signed by a stand-in CI key
# that a stand-in statement names (release-sign-macos-manifest.sh, as
# macos-manifest-standin runs it), with macOS's own bash and ssh-keygen.
step_release_sign() {
  set -euo pipefail
  version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
  keys="$RUNNER_TEMP/stand-in-apple"
  one="$RUNNER_TEMP/release-try-one.keychain-db"
  keychain="$RUNNER_TEMP/release-try.keychain-db"
  scripts/release-stand-in-apple.sh "$keys" 0000000000
  trap 'scripts/release-keychain-macos.sh delete "$one"; scripts/release-keychain-macos.sh delete "$keychain"' EXIT
  # Its ::error:: line goes to a file: in the log, GitHub would show it as
  # an error of the run.
  if APPLE_DEVELOPER_ID_P12="$(base64 < "$keys/application.p12")" \
    APPLE_DEVELOPER_ID_PASSWORD="$(cat "$keys/application.password")" \
    APPLE_DEVELOPER_ID_INSTALLER_P12="$(base64 < "$keys/installer.p12")" \
    scripts/release-keychain-macos.sh create "$one" 0000000000 "$RUNNER_TEMP/identities-half" 2> "$RUNNER_TEMP/half.txt"; then
    echo "release-keychain-macos.sh took an installer .p12 without its password"
    exit 1
  fi
  grep -qF "only one of APPLE_DEVELOPER_ID_INSTALLER_P12 and APPLE_DEVELOPER_ID_INSTALLER_PASSWORD is set" "$RUNNER_TEMP/half.txt"
  echo "an installer .p12 without its password: refused"
  APPLE_DEVELOPER_ID_P12="$(base64 < "$keys/developer-id.p12")" APPLE_DEVELOPER_ID_PASSWORD="$(cat "$keys/password")" \
    scripts/release-keychain-macos.sh create "$one" 0000000000 "$RUNNER_TEMP/identities-one"
  scripts/release-keychain-macos.sh delete "$one"
  APPLE_DEVELOPER_ID_P12="$(base64 < "$keys/application-with-intermediate.p12")" \
    APPLE_DEVELOPER_ID_PASSWORD="$(cat "$keys/application-with-intermediate.password")" \
    APPLE_DEVELOPER_ID_INSTALLER_P12="$(base64 < "$keys/installer-with-intermediate.p12")" \
    APPLE_DEVELOPER_ID_INSTALLER_PASSWORD="$(cat "$keys/installer-with-intermediate.password")" \
    scripts/release-keychain-macos.sh create "$one" 0000000000 "$RUNNER_TEMP/identities-intermediate" |
    tee "$RUNNER_TEMP/intermediate.txt"
  grep -qF "Apple's Developer ID intermediate certificate (G2) is in the job keychain" "$RUNNER_TEMP/intermediate.txt"
  scripts/release-keychain-macos.sh delete "$one"
  APPLE_DEVELOPER_ID_P12="$(base64 < "$keys/application.p12")" \
    APPLE_DEVELOPER_ID_PASSWORD="$(cat "$keys/application.password")" \
    APPLE_DEVELOPER_ID_INSTALLER_P12="$(base64 < "$keys/installer.p12")" \
    APPLE_DEVELOPER_ID_INSTALLER_PASSWORD="$(cat "$keys/installer.password")" \
    scripts/release-keychain-macos.sh create "$keychain" 0000000000 "$RUNNER_TEMP/identities"
  cmp "$RUNNER_TEMP/identities-one" "$RUNNER_TEMP/identities"
  cmp "$RUNNER_TEMP/identities-intermediate" "$RUNNER_TEMP/identities"
  echo "one .p12 with both identities, and one for each with Apple's intermediate or without, give the same two"
  scripts/release-sign-macos.sh --version "$version" --team 0000000000 --built target/release-try/out \
    --out target/release-try/signed --identities "$RUNNER_TEMP/identities" --stand-in
  pkgutil --payload-files "target/release-try/signed/tsubame-$version-macos-arm64.pkg" |
    grep -F 'tsubame.app/Contents/MacOS/tsubame-host'
  rm -rf "$RUNNER_TEMP/stand-in-update" target/release-try/stand-in-update target/release-try/manifest
  scripts/release-stand-in-keys.sh "$RUNNER_TEMP/stand-in-update" target/release-try/stand-in-update
  MINIMUM_VERSION=0.1.0 UPDATE_CI_KEY="$(cat "$RUNNER_TEMP/stand-in-update/ci")" \
    SUMS="$(tr '\n' ';' < target/release-try/signed/SHA256SUMS)" \
    scripts/release-sign-macos-manifest.sh --version "$version" --mode rehearsal \
    --signed target/release-try/signed --out target/release-try/manifest --stand-in target/release-try/stand-in-update
  grep -F "\"name\": \"tsubame-$version-macos-arm64.pkg\"" target/release-try/manifest/tsubame-update-macos.json
  (cd target/release-try/signed && shasum -a 256 -c SHA256SUMS)
  update_check_standin "$version"
}

# The macOS updater (its test build, which trusts the stand-in main key) on
# the package signed above, with a manifest that names the stand-in keys:
# the chain, the version and the package's SHA-256 pass, and pkgutil, asked
# for real, refuses the package. Its signer's name says "Developer ID
# Installer: ... (0000000000)", the Team ID the build expects, but Apple
# did not issue the certificate.
update_check_standin() {
  version=$1
  updater=target/update-test/tsubame-update-test
  [ -x "$updater" ] || packaging/macos/build-update-test.sh "$updater"
  keys="$RUNNER_TEMP/stand-in-update"
  files=target/release-try/update-check
  package="tsubame-$version-macos-arm64.pkg"
  rm -rf "$files" "$keys/spare" "$keys/spare.pub"
  mkdir -p "$files"
  cp "target/release-try/signed/$package" "$files/"
  ssh-keygen -q -t rsa -b 4096 -N "" -C "stand-in spare" -f "$keys/spare"
  python3 -I -B scripts/release-manifest.py --version "$version" --minimum-version 0.1.0 \
    --authenticode off --platform macos --output "$files/tsubame-update-macos.json" "$files/$package" > /dev/null
  owner_fp=$(ssh-keygen -l -E sha256 -f "$keys/owner.pub" | awk '{ print $2 }')
  spare_fp=$(ssh-keygen -l -E sha256 -f "$keys/spare.pub" | awk '{ print $2 }')
  sed -i '' -e "s|\"signing\": \"SHA256:[^\"]*\"|\"signing\": \"$owner_fp\"|" \
    -e "s|\"spare\": \"SHA256:[^\"]*\"|\"spare\": \"$spare_fp\"|" "$files/tsubame-update-macos.json"
  ssh-keygen -q -Y sign -n tsubame-update-macos -f "$keys/ci" "$files/tsubame-update-macos.json"
  cp target/release-try/stand-in-update/ci-key.json "$files/tsubame-update-key.json"
  cp target/release-try/stand-in-update/ci-key.json.sig "$files/tsubame-update-key.json.sig"
  # In App Sandbox: the configuration in its environment, the files on
  # its standard input.
  config=$(printf 'server http://127.0.0.1:9\nsigning %s\nspare %s\nteam 0000000000\n' \
    "$(cat "$keys/owner.pub")" "$(cat "$keys/spare.pub")")
  send() {
    for file in "$@"; do
      printf '%s\n%s\n' "$(basename "$file")" "$(stat -f %z "$file")"
      cat "$file"
    done
  }
  if send "$files/tsubame-update-macos.json" "$files/tsubame-update-macos.json.sig" \
    "$files/tsubame-update-key.json" "$files/tsubame-update-key.json.sig" "$files/$package" |
    TSUBAME_UPDATE_TEST_CONFIG=$config "$updater" verify-release - 0.1.0 > "$files/said.txt" 2>&1; then
    cat "$files/said.txt"
    echo "the updater accepted a package signed by a stand-in"
    exit 1
  fi
  cat "$files/said.txt"
  pkgutil --check-signature "$files/$package" || true
  serial=$(sed -n 's/^  "serial": \([0-9][0-9]*\),$/\1/p' "$files/tsubame-update-key.json")
  grep -F "signed by the CI key, which statement $serial names" "$files/said.txt"
  grep -F "$package: the manifest's size and SHA-256" "$files/said.txt"
  grep -F "refused: $package: pkgutil: " "$files/said.txt"
  if grep -F "(no signature)" "$files/said.txt"; then
    echo "pkgutil found no signature on the stand-in-signed package"
    exit 1
  fi
}

macos_ci_main "$@"
