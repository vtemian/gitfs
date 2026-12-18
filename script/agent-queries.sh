#!/usr/bin/env bash
# Replay the tool calls inside the read-only agent shell.
# From the repository root, sudo bash script/wordpress-240.sh < script/agent-queries.sh
set -eu
id -u
ls /
cd /src
ls -1 *.php | wc -l
gitfs search --stdin . <<'END'
function wp_ajax_upload_attachment(
function media_handle_upload(
function wp_handle_upload(
END
grep -nH -o 'media_handle_upload(' ajax-actions.php
grep -nH -o '= wp_handle_upload(' media.php
gitfs search . 'move_uploaded_file('
grep -nH -o 'move_uploaded_file(' file.php
sed -n '1016,1018p' file.php
exit
