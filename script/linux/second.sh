#!/bin/sh
set -e
cd /notes
tree
cat todo
cd /linux/6.18
find drivers -name '*.rs' | sort > /notes/drivers/6.18
tree -P '*.rs' drivers/block/rnull
cd /notes
cut -d/ -f2 drivers/6.12 | sort -u > old
cut -d/ -f2 drivers/6.18 | sort -u > new
diff old new || test $? -eq 1
echo 'Rust files under drivers/' > draft
wc -l drivers/* | sed '$d' >> draft
mv draft report.txt
rm old new todo
tree
diff -r /history/handoff /notes | grep -v '\.keep$'
cat /history/handoff/todo
cat report.txt
exit
