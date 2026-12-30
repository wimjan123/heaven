#!/usr/bin/env bash
# Runs a command without a network and with files that only their owner can read. The films show a real person, and no package of somebody else
# that looks at them gets to send anything.
#
#     MOCAP_MODELS=<folder> tools/mocap/run.sh <python with torch and fastforks> tools/mocap/take.py <folder of a recording>
set -euo pipefail
exec systemd-run --user --wait --pipe --quiet --collect --nice=10 --working-directory="$PWD" \
  -p PrivateNetwork=yes -p UMask=0077 --setenv=PATH="$PATH" --setenv=MOCAP_MODELS="${MOCAP_MODELS:?where the models are}" -- "$@"
