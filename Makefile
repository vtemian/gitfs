PREFIX ?= /usr/local
CARGO ?= cargo
CARGO_TARGET_DIR ?= target

.PHONY: all install uninstall test test-mount test-github test-github-bastion test-protocol test-docker test-vagrant docker-context clean format lint verify-lint docs
all:
	$(CARGO) build --release --locked

.PHONY: macos-app macos-app-unsigned
macos-app:
	CARGO="$(CARGO)" CARGO_TARGET_DIR="$(CARGO_TARGET_DIR)" ./script/build-macos

macos-app-unsigned:
	CARGO="$(CARGO)" CARGO_TARGET_DIR="$(CARGO_TARGET_DIR)" ./script/build-macos --unsigned

install: all
	install -d "$(DESTDIR)$(PREFIX)/bin"
	install -m 0755 "$(CARGO_TARGET_DIR)/release/gitfs" "$(DESTDIR)$(PREFIX)/bin/gitfs"

uninstall:
	rm -f "$(DESTDIR)$(PREFIX)/bin/gitfs"

test:
	$(CARGO) test --locked --all-targets

test-mount:
	$(CARGO) test --locked --test mount -- --ignored --nocapture

test-github: export GIT_SSH_COMMAND = ssh -o BatchMode=yes -o StrictHostKeyChecking=yes $(if $(GITFS_GITHUB_KEY),-o IdentitiesOnly=yes -i "$$GITFS_GITHUB_KEY")
test-github:
	@test -n "$$GITFS_GITHUB_REPO" || { echo "Set GITFS_GITHUB_REPO=owner/repo to a dedicated GitHub sandbox"; exit 1; }
	$(CARGO) test --locked --features github-e2e --test mount -- github:: --ignored --nocapture --test-threads=1

test-github-bastion:
	./script/test-github-bastion

test-protocol:
	@test "$$(uname -s)" = Darwin || { echo "This test requires macOS 26+ and Xcode 26+"; exit 1; }
	mkdir -p "$(CARGO_TARGET_DIR)"
	xcrun swiftc -sdk "$$(xcrun --sdk macosx --show-sdk-path)" -target "$$(uname -m)-apple-macos26.0" \
	    -parse-as-library -application-extension -warnings-as-errors \
	    $(filter-out macos/Extension/FileSystem.swift,$(wildcard macos/Extension/*.swift)) \
	    macos/Tests/Client.swift -o "$(CARGO_TARGET_DIR)/test-fskit"
	$(CARGO) build --locked --bin gitfs
	GITFS_SWIFT_TEST="$(abspath $(CARGO_TARGET_DIR))/test-fskit" \
	    GITFS_TEST_CLI="$(abspath $(CARGO_TARGET_DIR))/debug/gitfs" \
	    $(CARGO) test --locked --bin gitfs -- --ignored --exact --nocapture \
	    fskit::channel::tests::swift_client search::macos::tests::search_cli

DOCKER_CONTEXT_TAR := target/gitfs-test.tar
DOCKER_BUILD := docker build -f Dockerfile.test -t gitfs-test -
DOCKER_RUN := docker run --rm --network=none --device=/dev/fuse --cap-add=SYS_ADMIN

docker-context:
	mkdir -p target
	COPYFILE_DISABLE=1 tar --format=ustar -cf $(DOCKER_CONTEXT_TAR) Dockerfile.test .dockerignore Makefile Cargo.toml Cargo.lock src docs/arguments.md tests/mount.rs tests/mount/github.rs

test-docker: docker-context
	$(DOCKER_BUILD) < $(DOCKER_CONTEXT_TAR)
	$(DOCKER_RUN) $(DOCKER_TEST_FLAGS) gitfs-test

test-vagrant: docker-context
	vagrant up rust --provider=virtualbox --provision
	vagrant upload $(DOCKER_CONTEXT_TAR) /home/vagrant/gitfs-test.tar rust
	vagrant ssh rust --no-tty -c 'sudo $(DOCKER_BUILD) < /home/vagrant/gitfs-test.tar && sudo $(DOCKER_RUN) --security-opt apparmor=unconfined gitfs-test'

clean:
	$(CARGO) clean

format:
	$(CARGO) fmt --all

lint verify-lint:
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --locked --all-targets --all-features -- -D warnings

docs:
	$(CARGO) doc --locked --no-deps --document-private-items
