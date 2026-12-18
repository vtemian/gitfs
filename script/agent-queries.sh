# Run inside the first shell by wordpress-240.sh.
set -eu
cd /src
gitfs search --stdin . <<'END'
function wp_handle_upload(
pre_move_uploaded_file
END
grep -no 'pre_move_uploaded_file' file.php
grep -no 'move_uploaded_file(' file.php
echo 'file.php:1014 pre_move_uploaded_file' > /notes/upload.md
echo 'When did this hook land?' >> /notes/upload.md
cat /notes/upload.md
exit
