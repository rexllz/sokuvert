#!/bin/sh
# Test the installed sokuvert in a session of its own, without a screen: run.sh gnome|kde|sway FOLDER
# FOLDER has the program desktop-test and gets the pictures. The model has to be installed.
set -eu
desktop=$1
cd "$2"
folder=$PWD
export XDG_RUNTIME_DIR="$folder/run" XDG_CONFIG_HOME="$folder/config" LIBGL_ALWAYS_SOFTWARE=1
mkdir -p "$XDG_CONFIG_HOME/sokuvert"
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY DISPLAY || true
sokuvert language zh
sokuvert stop || true

# The part that runs inside the session.
cat > inside.sh <<INSIDE
#!/bin/sh
cd "$folder"
sokuvert status
if timeout 200 ./desktop-test; then echo passed > result; else echo failed > result; fi
sokuvert stop
INSIDE
chmod +x inside.sh
rm -f result

case $desktop in
sway)
    # This version tells a new surface about the pointer only once it moves. Later ones do it at once again.
    case $(sway --version) in *" 1.11"*) export LONELY=1 ;; esac
    cat > sway.conf <<CONFIG
output * resolution 1280x800
bindsym Mod1+t exec sokuvert
bindsym Mod1+Shift+t exec sokuvert type
exec "SHORTCUT=1 ICON=1 PICTURE=grim ./inside.sh > test.log 2>&1; swaymsg exit"
CONFIG
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman timeout 260 sway -c sway.conf > desktop.log 2>&1 || true
    ;;
kde)
    # No pictures: the screenshot program of KDE needs the whole desktop.
    export KWIN_WAYLAND_NO_PERMISSION_CHECKS=1
    timeout 260 dbus-run-session kwin_wayland --virtual --width 1280 --height 800 --no-lockscreen \
        --exit-with-session "sh -c 'ICON=1 $folder/inside.sh > $folder/test.log 2>&1'" > desktop.log 2>&1 || true
    ;;
gnome)
    cat > gnome.sh <<'SESSION'
keys=org.gnome.settings-daemon.plugins.media-keys
place=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings
gsettings set org.gnome.desktop.interface enable-hot-corners false
gsettings set org.gnome.shell welcome-dialog-last-shown-version 999
gsettings set $keys custom-keybindings "['$place/one/', '$place/two/']"
for each in "one <Alt>t sokuvert" "two <Alt><Shift>t sokuvert type"; do
    set -- $each
    item=$keys.custom-keybinding:$place/$1/
    gsettings set $item name "$1"
    gsettings set $item binding "$2"
    shift 2
    gsettings set $item command "$*"
done
gnome-shell --headless --unsafe-mode --virtual-monitor 1280x800 --wayland-display test-0 &
shell=$!
shelled() { gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell --method "$@"; }
for i in $(seq 60); do shelled org.gnome.Shell.Eval 1 2> /dev/null && break; sleep 0.5; done
sleep 3
export WAYLAND_DISPLAY=test-0 DISPLAY=:0
$(ls /usr/libexec/gsd-media-keys /usr/lib/gnome-settings-daemon/gsd-media-keys 2> /dev/null | head -n 1) &
# A window that has the keyboard, as in real use.
zenity --entry --text "another window" &
sleep 3
shelled org.gnome.Shell.Eval 'Main.overview.hide()'
sleep 2
cat > picture.sh <<'PICTURE'
gdbus call --session --dest org.gnome.Shell.Screenshot --object-path /org/gnome/Shell/Screenshot \
    --method org.gnome.Shell.Screenshot.Screenshot true false "$PWD/$1"
PICTURE
SHORTCUT=1 PICTURE="sh picture.sh" ./inside.sh > test.log 2>&1
kill $shell
SESSION
    timeout 280 dbus-run-session sh gnome.sh > desktop.log 2>&1 || true
    ;;
esac
cat test.log || true
if [ "$(cat result 2> /dev/null)" != passed ]; then
    echo "=== the desktop said"
    tail -n 60 desktop.log
    exit 1
fi
