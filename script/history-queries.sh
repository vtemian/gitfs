# Commands for the fresh shell after the first checkout is gone.
cd /notes
tree
cat todo
cd /history
cd "$(ls | tail -1)"
old=$PWD/$(ls | tail -1)/notes
cd /wp/current/wp-content/themes
ls -d */ > /notes/themes/2026
cd /notes
diff themes/2015 themes/2026 | grep '^>'
echo 'WordPress theme counts' > draft
wc -l themes/* | sed '$d' >> draft
cat draft
mv draft report.txt
rm todo
tree
cd "$old"
diff -r . /notes | grep -v '\.keep$'
cat todo
cat /notes/report.txt
exit
