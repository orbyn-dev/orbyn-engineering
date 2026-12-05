// One fake adb, emulator and xcrun program, run by two suites: the unit device tests
// (orbyn-core/src/devices/test_support.rs) and the edge device tests
// (orbynd/tests/devices.rs). Both run it as `node <script> <tool> <fake-dir> <args...>`:
// the unit tests put the two in their fixed tool prefix, and the edge tests' per-tool
// launcher script puts the same two in front of the service's argv. The files in the fake
// dir pick the answer, so each case is a fixture file rather than a different program.
//
// Every call is appended to calls.ndjson before it answers. Files the tests use (for example):
//   calls.ndjson          every {tool, args} this program was run with
//   action_started        the pid of the action that is running now
//   action_delay_ms       sleep before an action answers (the busy case)
//   action_hold           "1" holds an action until the test deletes this file (a gate, not a timer)
//   screenshot_hold       "1" holds a screenshot until the test deletes this file (a gate, not a timer)
//   action_timeout        hang an action past the service's timeout
//   action_exit           exit code for an action (2 is tool_failed)
//   action_stdout_bytes   bytes an action writes before exiting
//   screenshot_bytes      size of the PNG a screenshot answers
//   screenshot_text       text placed in the PNG after its magic bytes
//   screenshot_png        "0" answers bytes that are not a PNG
//   android_mode          "flat", "foldable", "timeout" or "fail"
//   ios_mode              "normal", "timeout" or "fail"
//   booted, ios_booted    "0" lists the device as missing or shutdown
//   boot_fail             exit code for `simctl boot` (149 answers "already booted"); boot and shutdown update the list
//   fold, hinge           the emulator's posture and hinge angle
//   wm_size               the Physical size line for `wm size` (1080x2400)
//   wm_size_override      the Override size line for `wm size` (none by default)
//   wm_size_fail          "1" exits non-zero for `wm size`
//   wm_size_timeout       "1" hangs `wm size` past the service's timeout
//   ui_appearance         the iOS appearance read and write (`light`/`dark`)
//   ui_increase_contrast  the iOS contrast read and write (`enabled`/`disabled`)
//   ui_content_size       the iOS content-size read and write (a category)
//   uimode_night          the Android night-mode read and write (`yes`/`no`/`auto`)
//   high_contrast         the Android high-text-contrast read and write (`1`/`0`/`null`)
//   animator_scale        the Android animator scale read and write (`0` or a number)
//   font_scale            the Android font-scale read and write (a number)
//   ios_apps              the `simctl listapps` text
//   android_apps          the `pm list packages -3` text
//   push_payload          the content of the file `simctl push` was handed
//   read_exit             exit code for a new read (2 leaves its field Unknown)
//   dumpsys_package       the `dumpsys package <pkg>` text; dumpsys_package_<pkg> answers for that package alone
//   dumpsys_package_timeout  "1" hangs `dumpsys package` past the service's timeout
//   uiautomator_dump      the text `exec-out uiautomator dump /dev/tty` answers (default: a small screen with a trailing notice)
//   uiautomator_exit      exit code for the uiautomator dump (default 0)
//   uiautomator_timeout   "1" hangs the uiautomator dump past the service's timeout
//   The new writes (`simctl privacy|location|push|ui ...`, `settings put`,
//   `cmd uimode night yes|no`, `pm grant|revoke`, `emu geo fix`) are actions too.
//   avd_list              the text `emulator -list-avds` answers (default Pixel_8 and Tablet)
//   emulator_exit         `emulator -avd <name>`: exit at once with this code (a number), or hang when absent
//   emulator_signal       `emulator -avd <name>`: kill itself at once with this signal (SIGKILL, SIGTERM)
//   emulator_boots        "1": a started emulator writes booted=1, so `adb devices` lists it (booted=0 on exit)
//   emulator_ignore_term  "1": the started emulator ignores SIGTERM (only SIGKILL ends it)
//   emulator_lifetime_ms  how long a started emulator lives when nothing stops it (default 120000)
//   emu_kill_ignored      "1": `adb emu kill` is a no-op, so the emulator keeps running
//   emulator_pid          the pid of the last `emulator -avd` child; emulator_stop ends it (`adb emu kill` writes it)
//   developer_dir_required  the DEVELOPER_DIR a simctl call needs (else it fails like the command-line tools)
//   adb_version, emulator_version, xcrun_version   stdout for that tool's version argv
//   adb_version_exit, emulator_version_exit, xcrun_version_exit   its exit code
//   adb_version_stderr, emulator_version_stderr, xcrun_version_stderr   its stderr
//
// The unit tests came first and own the defaults below; the edge tests set the files
// they need, so one program is the source of truth for both.

const fs = require('node:fs');
const path = require('node:path');

const [tool, dir, ...args] = process.argv.slice(2);
// A started emulator stays alive on its timers, so the final "unknown tool" exit must not run for it.
let keepAlive = false;
fs.mkdirSync(dir, { recursive: true });
fs.appendFileSync(path.join(dir, 'calls.ndjson'), JSON.stringify({ tool, args }) + '\n');

const read = (name, fallback) => {
  try { return fs.readFileSync(path.join(dir, name), 'utf8').trim(); }
  catch { return fallback; }
};
const write = (name, value) => fs.writeFileSync(path.join(dir, name), String(value));
const sleep = (ms) => {
  const cell = new Int32Array(new SharedArrayBuffer(4));
  Atomics.wait(cell, 0, 0, ms);
};
const exit = (code, text) => {
  if (text) fs.writeSync(2, text + '\n');
  process.exit(code);
};
const png = (size) => {
  const magic = Buffer.from('89504e470d0a1a0a', 'hex');
  const text = Buffer.from(read('screenshot_text', ''));
  const body = Buffer.concat([text, Buffer.alloc(Math.max(0, size - magic.length - text.length), 0x41)]);
  return Buffer.concat([magic, body.subarray(0, Math.max(0, size - magic.length))]);
};
const writeAll = (data) => {
  const bytes = Buffer.isBuffer(data) ? data : Buffer.from(data);
  let offset = 0;
  while (offset < bytes.length) offset += fs.writeSync(1, bytes, offset);
};
const version = (name, fallback) => {
  const text = read(`${name}_version`, fallback);
  if (text) fs.writeSync(1, text);
  const code = Number(read(`${name}_version_exit`, '0'));
  if (code !== 0) exit(code, read(`${name}_version_stderr`, 'tool version failed'));
  process.exit(0);
};
const action = (args) =>
  (args.includes('emu') && (args.includes('fold') || args.includes('unfold') || args.includes('kill') || args.includes('set') || (args.includes('geo') && args.includes('fix'))))
  || (args.includes('settings') && args.includes('put'))
  || (args.includes('input') && (args.includes('keyevent') || args.includes('tap') || args.includes('swipe') || args.includes('text')))
  || (args.includes('cmd') && args.includes('uimode') && (args.includes('yes') || args.includes('no')))
  || (args.includes('pm') && (args.includes('grant') || args.includes('revoke')))
  || args.includes('privacy')
  || args.includes('location')
  || args.includes('push')
  || (args.includes('ui') && (
    (args.includes('appearance') && (args.includes('light') || args.includes('dark')))
    || (args.includes('increase_contrast') && (args.includes('enabled') || args.includes('disabled')))
    || (args.includes('content_size') && args.length >= 5)
  ));
const maybeAction = () => {
  if (!action(args)) return false;
  write('action_started', process.pid);
  if (read('action_timeout', '0') === '1') {
    write('pid', process.pid);
    sleep(30000);
    process.exit(0);
  }
  // A held action waits on the gate file, not on the clock, so a loaded machine cannot let it finish early.
  for (let waited = 0; read('action_hold', '0') === '1' && waited < 30000; waited += 20) sleep(20);
  const delay = Number(read('action_delay_ms', '0'));
  if (delay > 0) sleep(delay);
  const code = Number(read('action_exit', '0'));
  if (code !== 0) exit(code, 'tool refused');
  const bytes = Number(read('action_stdout_bytes', '0'));
  if (bytes > 0) writeAll(Buffer.alloc(bytes, 0x78));
  return true;
};
const maybeReadFail = () => {
  const code = Number(read('read_exit', '0'));
  if (code !== 0) exit(code, 'read failed');
};

if (tool === 'adb') {
  if (args.length === 1 && args[0] === 'version') {
    version('adb', 'Android Debug Bridge version 1.0.41\nVersion 35.0.2-12147458\nInstalled as /fake/adb\nRunning on Linux 6.0\n');
  }
  if (read('android_mode', 'flat') === 'fail') exit(2, 'adb broke');
  if (args[0] === 'devices' && read('android_mode', 'flat') === 'timeout') {
    write('pid', process.pid);
    sleep(30000);
    process.exit(0);
  }
  if (args[0] === 'devices') {
    const delay = Number(read('list_delay_ms', '0'));
    if (delay > 0) sleep(delay);
    fs.writeSync(1, 'List of devices attached\n');
    if (read('booted', '1') !== '0') fs.writeSync(1, 'emulator-5554\tdevice\n');
    process.exit(0);
  }
  if (args.includes('emu') && args.includes('avd') && args.includes('name')) {
    if (read('avd_name_fail', '0') === '1') exit(2, 'no avd name');
    const name = read('android_mode', 'flat') === 'foldable' ? 'Pixel_Fold' : 'Pixel_8';
    fs.writeSync(1, name + '\nOK\n');
    process.exit(0);
  }
  if (args.includes('getprop') && args.includes('sys.boot_completed')) {
    if (read('boot_probe_fail', '0') === '1') exit(2, 'no answer');
    fs.writeSync(1, read('boot_completed', '1') + '\n');
    process.exit(0);
  }
  if (args.includes('getprop') && args.includes('ro.build.version.release')) {
    fs.writeSync(1, '14\n');
    process.exit(0);
  }
  if (args.includes('dumpsys') && args.includes('package')) {
    maybeReadFail();
    if (read('dumpsys_package_timeout', '0') === '1') {
      sleep(30000);
      process.exit(0);
    }
    const pkg = args[args.length - 1];
    const fallback = [
      'Packages:',
      '  Package [' + pkg + '] (abc123):',
      '    install permissions:',
      '      android.permission.INTERNET: granted=true',
      '    User 0: ceDataInode=1 installed=true hidden=false',
      '      runtime permissions:',
      '        android.permission.CAMERA: granted=true',
      '        android.permission.READ_CONTACTS: granted=false, flags=[ USER_SET]',
      '        android.permission.POST_NOTIFICATIONS: granted=true, flags=[ ]',
      '    Shared libraries:',
      '      android.permission.RECORD_AUDIO: granted=true',
    ].join('\n');
    fs.writeSync(1, read('dumpsys_package_' + pkg, read('dumpsys_package', fallback)) + '\n');
    process.exit(0);
  }
  if (args.includes('exec-out') && args.includes('uiautomator')) {
    if (read('uiautomator_timeout', '0') === '1') {
      write('pid', process.pid);
      sleep(30000);
      process.exit(0);
    }
    const code = Number(read('uiautomator_exit', '0'));
    if (code !== 0) exit(code, 'uiautomator failed');
    const attrs = (text, desc, cls, bounds, password) =>
      'text="' + text + '" resource-id="" class="' + cls + '" package="com.example.app" content-desc="' + desc + '" checkable="false" clickable="true" enabled="true" password="' + password + '" bounds="' + bounds + '"';
    const fallback =
      "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>"
      + '<hierarchy rotation="0">'
      + '<node index="0" ' + attrs('', '', 'android.widget.FrameLayout', '[0,0][1080,2400]', 'false') + '>'
      + '<node index="0" ' + attrs('Sign in', '', 'android.widget.Button', '[100,200][500,320]', 'false') + ' />'
      + '<node index="1" ' + attrs('', 'Open menu', 'android.widget.ImageButton', '[10,20][110,120]', 'false') + ' />'
      + '</node></hierarchy>\nUI hierchary dumped to: /dev/tty\n';
    fs.writeSync(1, read('uiautomator_dump', fallback));
    process.exit(0);
  }
  if (args.includes('dumpsys') && args.includes('input')) {
    fs.writeSync(1, 'Input Reader\n  SurfaceOrientation: ' + read('orientation', '0') + '\n');
    process.exit(0);
  }
  if (args.includes('cmd') && args.includes('device_state') && args.includes('print-states')) {
    if (read('foldable_read', '1') === '0') exit(2, 'no device_state');
    if (read('android_mode', 'flat') === 'foldable') {
      fs.writeSync(1, "Supported states: [\n  DeviceState{identifier=0, name='CLOSED'},\n  DeviceState{identifier=1, name='HALF_OPENED'},\n  DeviceState{identifier=2, name='OPENED'},\n]\n");
    } else {
      fs.writeSync(1, "Supported states: [\n  DeviceState{identifier=0, name='UNFOLDED'},\n]\n");
    }
    process.exit(0);
  }
  if (args.includes('cmd') && args.includes('device_state') && args.includes('print-state')) {
    if (read('android_mode', 'flat') === 'foldable') {
      const fold = read('fold', 'opened');
      fs.writeSync(1, (fold === 'closed' ? '0' : fold === 'half_opened' ? '1' : '2') + '\n');
    } else {
      fs.writeSync(1, '0\n');
    }
    process.exit(0);
  }
  if (args.includes('sensor') && args.includes('get') && args.includes('hinge-angle0')) {
    fs.writeSync(1, read('hinge', '180') + '\nOK\n');
    process.exit(0);
  }
  if (args.includes('wm') && args.includes('size')) {
    if (read('wm_size_fail', '0') === '1') exit(2, 'no wm size');
    if (read('wm_size_timeout', '0') === '1') {
      write('pid', process.pid);
      sleep(30000);
      process.exit(0);
    }
    const physical = read('wm_size', '1080x2400');
    const override = read('wm_size_override', '');
    if (physical) fs.writeSync(1, 'Physical size: ' + physical + '\n');
    if (override) fs.writeSync(1, 'Override size: ' + override + '\n');
    process.exit(0);
  }
  if (args.includes('cmd') && args.includes('uimode') && args.includes('night')) {
    if (args.includes('yes') || args.includes('no')) {
      write('uimode_night', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, 'Night mode: ' + read('uimode_night', 'no') + '\n');
    process.exit(0);
  }
  if (args.includes('settings') && args.includes('high_text_contrast_enabled')) {
    if (args.includes('put')) {
      write('high_contrast', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('high_contrast', 'null') + '\n');
    process.exit(0);
  }
  if (args.includes('settings') && args.includes('animator_duration_scale')) {
    if (args.includes('put')) {
      write('animator_scale', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('animator_scale', '1.0') + '\n');
    process.exit(0);
  }
  if (args.includes('settings') && args.includes('font_scale')) {
    if (args.includes('put')) {
      write('font_scale', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('font_scale', '1.0') + '\n');
    process.exit(0);
  }
  if (args.includes('pm') && args.includes('list') && args.includes('packages')) {
    maybeReadFail();
    fs.writeSync(1, read('android_apps', 'package:com.example.app\npackage:com.orbyn.preview') + '\n');
    process.exit(0);
  }
  if (args.includes('pm') && (args.includes('grant') || args.includes('revoke'))) {
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('emu') && args.includes('geo') && args.includes('fix')) {
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('exec-out') && args.includes('screencap')) {
    // A held screenshot waits on the gate file, not on the clock.
    for (let waited = 0; read('screenshot_hold', '0') === '1' && waited < 30000; waited += 20) sleep(20);
    const delay = Number(read('screenshot_delay_ms', '0'));
    if (delay > 0) sleep(delay);
    const size = Number(read('screenshot_bytes', '64'));
    writeAll(read('screenshot_png', '1') === '1' ? png(size) : Buffer.from('not a png'));
    process.exit(0);
  }
  if (args.includes('emu') && args.includes('fold')) { write('fold', 'closed'); write('hinge', '0'); if (maybeAction()) process.exit(0); }
  if (args.includes('emu') && args.includes('unfold')) { write('fold', 'opened'); write('hinge', '180'); if (maybeAction()) process.exit(0); }
  if (args.includes('emu') && args.includes('kill')) {
    if (read('emu_kill_ignored', '0') !== '1') { write('booted', '0'); write('emulator_stop', '1'); }
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('sensor') && args.includes('set') && args.includes('hinge-angle0')) {
    const angle = args[args.length - 1];
    write('hinge', angle);
    write('fold', angle === '0' ? 'closed' : angle === '180' ? 'opened' : 'half_opened');
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('settings') && args.includes('user_rotation')) {
    write('orientation', args[args.length - 1]);
    if (maybeAction()) process.exit(0);
  }
  if (maybeAction()) process.exit(0);
  process.exit(0);
}

if (tool === 'emulator') {
  if (args.length === 1 && args[0] === '-version') {
    version('emulator', 'Android emulator version 35.1.4.0 (build_id 11672324) (CL:N/A)\nCopyright (C) 2006-2023 The Android Open Source Project and more contributors\n');
  }
  if (read('android_mode', 'flat') === 'fail') exit(2, 'emulator broke');
  if (args.includes('-list-avds')) {
    const listed = read('avd_list', '');
    fs.writeSync(1, listed ? listed + '\n' : read('android_mode', 'flat') === 'foldable' ? 'Pixel_Fold\nTablet\n' : 'Pixel_8\nTablet\n');
    process.exit(0);
  }
  if (args.includes('-avd')) {
    // A long-running child like the real emulator: it ends on `adb emu kill`, a signal, its lifetime or when the fake dir goes.
    const stop = path.join(dir, 'emulator_stop');
    try { fs.unlinkSync(stop); } catch { }
    write('emulator_pid', process.pid);
    const code = read('emulator_exit', '');
    if (code !== '') { write('booted', '0'); process.exit(Number(code)); }
    const signal = read('emulator_signal', '');
    if (signal) { write('booted', '0'); process.kill(process.pid, signal); sleep(5000); process.exit(0); }
    if (read('emulator_boots', '0') === '1') write('booted', '1');
    if (read('emulator_ignore_term', '0') === '1') process.on('SIGTERM', () => { });
    keepAlive = true;
    const started = Date.now();
    const lifetime = Number(read('emulator_lifetime_ms', '120000'));
    setInterval(() => {
      const gone = !fs.existsSync(dir);
      if (gone || fs.existsSync(stop) || Date.now() - started > lifetime) {
        if (!gone) { try { fs.unlinkSync(stop); } catch { } write('booted', '0'); }
        process.exit(0);
      }
    }, 25);
  } else {
    process.exit(0);
  }
}

if (tool === 'xcrun') {
  // `developer_dir_required` holds the folder a simctl call must carry in DEVELOPER_DIR; without it the fake
  // fails the way xcrun does when the command-line tools are the active developer folder.
  const requiredDir = read('developer_dir_required', '');
  if (requiredDir && args[0] === 'simctl' && process.env.DEVELOPER_DIR !== requiredDir) {
    exit(72, "xcode-select: error: tool 'simctl' requires Xcode, but active developer directory '/Library/Developer/CommandLineTools' is a command line tools instance");
  }
  if (args.length === 1 && args[0] === '--version') version('xcrun', 'xcrun version 66.\n');
  if (read('ios_mode', 'normal') === 'fail') exit(2, 'simctl broke');
  if (read('ios_mode', 'normal') === 'timeout') {
    write('pid', process.pid);
    sleep(30000);
    process.exit(0);
  }
  if (args.includes('list') && args.includes('--json')) {
    const booted = read('ios_booted', '1') !== '0';
    const available = read('ios_available', '1') !== '0';
    const payload = { devices: {
      'com.apple.CoreSimulator.SimRuntime.iOS-26-1': [
        { udid: 'UDID-1', name: 'iPhone 17 Pro', state: booted ? 'Booted' : 'Shutdown', isAvailable: true },
        { udid: 'UDID-2', name: 'iPhone Fold', state: read('ios_fold_state', 'Shutdown'), isAvailable: available },
      ],
      'com.apple.CoreSimulator.SimRuntime.watchOS-11-0': [
        { udid: 'WATCH-1', name: 'Watch', state: 'Shutdown', isAvailable: true },
      ],
    } };
    fs.writeSync(1, JSON.stringify(payload));
    process.exit(0);
  }
  if (args.includes('listapps')) {
    maybeReadFail();
    fs.writeSync(1, read('ios_apps', '{\n    "com.apple.Preferences" = {\n        ApplicationType = System;\n        Bundle = "com.apple.Preferences";\n    };\n    "com.example.app" = {\n        ApplicationType = User;\n        Bundle = "com.example.app";\n    };\n}') + '\n');
    process.exit(0);
  }
  if (args.includes('io') && args.includes('screenshot')) {
    const file = args[args.length - 1];
    const fail = Number(read('screenshot_exit', '0'));
    if (fail !== 0) exit(fail, 'screenshot failed');
    if (read('screenshot_timeout', '0') === '1') {
      write('pid', process.pid);
      sleep(30000);
      process.exit(0);
    }
    if (read('screenshot_symlink', '0') === '1') {
      fs.symlinkSync(path.join(dir, 'outside.png'), file);
      process.exit(0);
    }
    const size = Number(read('screenshot_bytes', '64'));
    fs.writeFileSync(file, png(size));
    process.exit(0);
  }
  // Xcode 27.2: `simctl ui <udid> home` does not exist and exits 117; Home is a launch of SpringBoard.
  if (args.includes('ui') && args.includes('home')) process.exit(117);
  if (args.includes('launch') && args.includes('com.apple.springboard')) process.exit(0);
  // `simctl boot|shutdown <udid>` move the simulator the list reads (UDID-1: ios_booted, UDID-2: ios_fold_state).
  // `boot_fail` holds the exit code a boot answers with (149 is simctl's "already booted").
  const bootState = (udid, state) => {
    if (udid === 'UDID-1') write('ios_booted', state === 'Booted' ? '1' : '0');
    else if (udid === 'UDID-2') write('ios_fold_state', state);
  };
  if (args.includes('boot')) {
    const code = Number(read('boot_fail', '0'));
    if (code === 149) exit(149, 'Unable to boot device in current state: Booted');
    if (code !== 0) exit(code, 'boot failed');
    bootState(args[args.length - 1], 'Booted');
    process.exit(0);
  }
  if (args.includes('shutdown')) { bootState(args[args.length - 1], 'Shutdown'); process.exit(0); }
  if (args.includes('ui') && args.includes('appearance')) {
    if (args.includes('light') || args.includes('dark')) {
      write('ui_appearance', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('ui_appearance', 'light') + '\n');
    process.exit(0);
  }
  if (args.includes('ui') && args.includes('increase_contrast')) {
    if (args.includes('enabled') || args.includes('disabled')) {
      write('ui_increase_contrast', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('ui_increase_contrast', 'disabled') + '\n');
    process.exit(0);
  }
  if (args.includes('ui') && args.includes('content_size')) {
    if (args.length >= 5) {
      write('ui_content_size', args[args.length - 1]);
      if (maybeAction()) process.exit(0);
    }
    maybeReadFail();
    fs.writeSync(1, read('ui_content_size', 'large') + '\n');
    process.exit(0);
  }
  if (args.includes('privacy')) {
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('push')) {
    const file = args[args.length - 1];
    try { write('push_payload', fs.readFileSync(file)); } catch { }
    if (maybeAction()) process.exit(0);
  }
  if (args.includes('location')) {
    if (maybeAction()) process.exit(0);
  }
  if (maybeAction()) process.exit(0);
  process.exit(0);
}

if (!keepAlive) exit(3, 'unknown tool');
