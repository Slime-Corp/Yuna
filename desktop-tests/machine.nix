# The test machine (docs/rules/test-machine.md): a virtual machine with a screen that the kernel plays,
# VKMS, a real logind, greetd, and a keyboard and a mouse made with uinput. What no headless test reaches
# runs in it. scripts/desktop-tests.sh builds and runs it; story.py says what is checked.
{ pkgs, ... }:
let
  python = pkgs.python3.withPackages (packages: [ packages.evdev ]);
  tool =
    name: file: runtimeInputs:
    pkgs.writeShellApplication {
      inherit name runtimeInputs;
      text = ''exec python3 -I ${file} "$@"'';
    };

  # Two screens on one display device, as a card with two monitors: VKMS makes several only when they are
  # described in configfs, before the device is enabled.
  playedScreens = pkgs.writeShellApplication {
    name = "played-screens";
    text = ''
      device=/sys/kernel/config/vkms/played
      mkdir "$device"
      for screen in 0 1; do
        mkdir "$device"/{crtcs/crtc,encoders/encoder,connectors/connector,planes/primary,planes/cursor}$screen
        echo 1 > "$device/planes/primary$screen/type" # DRM_PLANE_TYPE_PRIMARY
        echo 2 > "$device/planes/cursor$screen/type" # DRM_PLANE_TYPE_CURSOR
        for user in planes/primary planes/cursor encoders/encoder; do
          ln -s "$device/crtcs/crtc$screen" "$device/$user$screen/possible_crtcs/"
        done
        ln -s "$device/encoders/encoder$screen" "$device/connectors/connector$screen/possible_encoders/"
        echo 1 > "$device/connectors/connector$screen/status" # connected
      done
      echo 1 > "$device/enabled"
    '';
  };

  # What greetd starts once the user has logged in: Weston, which shows each client on a whole screen. Its
  # Vulkan renderer takes the first driver that the loader gives, here the one for the processor alone.
  session = pkgs.writeShellApplication {
    name = "played-session";
    runtimeInputs = [ pkgs.weston ];
    text = ''
      export VK_DRIVER_FILES=${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json
      exec systemd-cat --identifier=weston weston --backend=drm \
        --renderer=vulkan --socket=played --config=${westonConfiguration}
    '';
  };
  # A background that is not black, so that black is only ever a frame that is missing or put on purpose.
  westonConfiguration = pkgs.writeText "weston.ini" ''
    [core]
    shell=kiosk-shell.so
    idle-time=0

    [shell]
    background-color=0xff336699
  '';

  # A client that fills its screen with each colour written to $XDG_RUNTIME_DIR/colours: a terminal without its cursor,
  # whose background changes.
  coloured = pkgs.writeShellApplication {
    name = "coloured";
    runtimeInputs = [ pkgs.foot ];
    text = ''
      mkfifo "$XDG_RUNTIME_DIR/colours"
      exec foot --fullscreen ${pkgs.writeShellScript "colours" ''
        printf '\e[?25l'
        while read -r colour; do printf '\e]11;#%s\e\\' "$colour"; done <> "$XDG_RUNTIME_DIR/colours"
      ''}
    '';
  };
in
{
  name = "desktop-tests";
  testScript = builtins.readFile ./story.py;
  # Seconds: the story takes under one minute, and what waits for ever must not hold a machine of CI.
  globalTimeout = 300;

  nodes.machine = {
    # The latest: configfs came to VKMS lately, and LTS kernels lack it.
    boot.kernelPackages = pkgs.linuxPackages_latest;
    boot.kernelModules = [
      "uinput"
      "vkms"
    ];
    boot.extraModprobeConfig = "options vkms create_default_dev=0";
    virtualisation = {
      cores = 2;
      memorySize = 2048;
      graphics = false;
      # The played screens are the machine's only ones.
      qemu.options = [ "-vga none" ];
    };

    # logind asks polkit whether the user of a session may switch consoles.
    security.polkit.enable = true;
    # Mesa's GBM, with which a compositor allocates what it shows.
    hardware.graphics.enable = true;

    services.greetd = {
      enable = true;
      useTextGreeter = true;
      settings.default_session.command = "${pkgs.greetd}/bin/agreety --cmd ${session}/bin/played-session";
    };
    users.users.alice = {
      isNormalUser = true;
      password = "tests";
    };

    systemd.services.played-screens = {
      description = "The screens that the kernel plays";
      wantedBy = [ "multi-user.target" ];
      before = [ "greetd.service" ];
      requiredBy = [ "greetd.service" ];
      after = [
        "systemd-modules-load.service"
        "sys-kernel-config.mount"
      ];
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        ExecStart = "${playedScreens}/bin/played-screens";
      };
    };
    systemd.services.played-input = {
      description = "The keyboard and the mouse that the tests play";
      wantedBy = [ "multi-user.target" ];
      after = [ "systemd-modules-load.service" ];
      serviceConfig.ExecStart = "${python}/bin/python3 -I ${./input.py}";
    };

    environment.systemPackages = [
      (tool "refreshes" ./refreshes.py [ pkgs.python3 ])
      coloured
      pkgs.wev
    ];
    fonts.packages = [ pkgs.dejavu_fonts ];
  };
}
