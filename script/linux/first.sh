#!/bin/sh
set -e
cd /linux
tree -d -L 1
find 6.0 -name '*.rs' | wc -l
tree 6.1/samples/rust
grep description 6.1/samples/rust/rust_minimal.rs
mkdir /notes/drivers
cd /linux/6.1
find drivers -name '*.rs' | sort > /notes/drivers/6.1
cd /linux/6.12
find drivers -name '*.rs' | sort > /notes/drivers/6.12
sed -n '3p' drivers/block/rnull.rs
cd /notes
diff drivers/6.1 drivers/6.12 || test $? -eq 1
echo 'Which driver areas gained Rust by 6.18?' > todo
tree
exit
