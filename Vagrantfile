# The original Python development VM used the name "default". Keep its state separate.
Vagrant.configure("2") do |config|
  config.vm.define "rust" do |guest|
    guest.vm.box = "bento/ubuntu-24.04"
    guest.vm.box_version = ">= 202502.21.0"
    guest.vm.synced_folder ".", "/vagrant", disabled: true
    guest.vm.provider "virtualbox" do |vb|
      vb.memory = 4096
      vb.cpus = 2
    end

    # Docker runs inside the guest. Only the test build context is uploaded.
    guest.vm.provision "shell", inline: <<~SHELL
      set -eu
      if ! command -v docker >/dev/null; then
        apt-get update
        DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends docker.io
      fi
      systemctl start docker
      test -c /dev/fuse || modprobe fuse
      test -c /dev/fuse
      docker info --format '{{.OperatingSystem}} (Docker {{.ServerVersion}})'
    SHELL
  end
end
