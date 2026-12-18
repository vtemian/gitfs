# Commands for the first unprivileged shell in wordpress-240.sh.
tree -d -L 1 /wp/current
tree -d -L 1 /history/2010-01-02
mkdir /notes/themes
cd /history/2010-01-02/10-*/wp-content/themes
tree -d -L 1
ls -d */ > /notes/themes/2010
cd /history/2015-01-01/12-*/wp-content/themes
tree -d -L 1
ls -d */ > /notes/themes/2015
cd /notes
diff themes/2010 themes/2015 || test $? -eq 1
echo 'Compare with 2026 and save the counts.' > todo
tree
exit
