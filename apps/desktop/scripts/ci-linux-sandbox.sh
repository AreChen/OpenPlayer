#!/usr/bin/env bash
# Only for disposable GitHub runners. Desktop packages never change host policy.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_OS:-} == Linux ]]

probe() {
  /usr/bin/bwrap --unshare-all --unshare-user --disable-userns --die-with-parent \
    --new-session --cap-drop ALL --ro-bind /usr /usr --symlink usr/lib /lib \
    --symlink usr/lib64 /lib64 --dev /dev --tmpfs /tmp -- /usr/bin/true
}

if ! probe; then
  # Noble can allow userns creation yet deny loopback setup. Use Ubuntu's
  # restricted profile, which denies capabilities to the sandboxed child.
  test "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns)" = 1
  sudo apt-get install -y --no-install-recommends apparmor-profiles
  sudo apparmor_parser -a /usr/share/apparmor/extra-profiles/bwrap-userns-restrict
  probe
fi
