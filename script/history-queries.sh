# Run inside the second shell by wordpress-240.sh.
set -eu
cat /notes/upload.md
cd /history
f=wp-admin/includes/file.php
hook=pre_move_uploaded_file
for y in 2010 2015 2017 2018 2022 2026; do
  set -- "$y"-01-*/*
  echo "$y  $(grep -c "$hook" "$1/$f")"
done
grep -l "$hook" 2017-*/*/$f | head -1
grep -c "$hook" 2017-08-16/*/$f
echo '2017-08-16  d5e3ea444d' >> /notes/upload.md
exit
