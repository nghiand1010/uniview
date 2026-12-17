// Giả lập chuột / bàn phím trên máy được điều khiển (dùng nut-js, hỗ trợ Windows/macOS/Linux X11).
const { screen } = require('electron');

let nut = null;
let loadError = null;
try {
  nut = require('@nut-tree-fork/nut-js');
  nut.mouse.config.autoDelayMs = 0;
  nut.keyboard.config.autoDelayMs = 0;
} catch (err) {
  loadError = err;
  console.warn('[input] nut-js không tải được, chỉ có chế độ xem:', err.message);
}

// KeyboardEvent.code -> tên phím trong nut-js
const CODE_MAP = {
  Escape: 'Escape', Backquote: 'Grave', Minus: 'Minus', Equal: 'Equal', Backspace: 'Backspace',
  Tab: 'Tab', BracketLeft: 'LeftBracket', BracketRight: 'RightBracket', Backslash: 'Backslash',
  CapsLock: 'CapsLock', Semicolon: 'Semicolon', Quote: 'Quote', Enter: 'Return',
  ShiftLeft: 'LeftShift', ShiftRight: 'RightShift', Comma: 'Comma', Period: 'Period', Slash: 'Slash',
  ControlLeft: 'LeftControl', ControlRight: 'RightControl', AltLeft: 'LeftAlt', AltRight: 'RightAlt',
  MetaLeft: 'LeftSuper', MetaRight: 'RightSuper', Space: 'Space', ContextMenu: 'Menu',
  ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right',
  Insert: 'Insert', Delete: 'Delete', Home: 'Home', End: 'End', PageUp: 'PageUp', PageDown: 'PageDown',
  PrintScreen: 'Print', ScrollLock: 'ScrollLock', Pause: 'Pause', NumLock: 'NumLock',
  NumpadDivide: 'Divide', NumpadMultiply: 'Multiply', NumpadSubtract: 'Subtract', NumpadAdd: 'Add',
  NumpadEnter: 'Enter', NumpadDecimal: 'Decimal', NumpadEqual: 'NumPadEqual',
};
for (let i = 0; i <= 9; i++) {
  CODE_MAP[`Digit${i}`] = `Num${i}`;
  CODE_MAP[`Numpad${i}`] = `NumPad${i}`;
}
for (let i = 1; i <= 24; i++) CODE_MAP[`F${i}`] = `F${i}`;
for (let c = 65; c <= 90; c++) {
  const ch = String.fromCharCode(c);
  CODE_MAP[`Key${ch}`] = ch;
}

const pressedKeys = new Set();
const pressedButtons = new Set();
let queue = Promise.resolve();

function toKey(code) {
  const name = CODE_MAP[code];
  return name !== undefined ? nut.Key[name] : undefined;
}

function toButton(b) {
  return b === 2 ? nut.Button.RIGHT : b === 1 ? nut.Button.MIDDLE : nut.Button.LEFT;
}

// Toạ độ chuẩn hoá (0..1) trên màn hình chính -> toạ độ hệ điều hành
function toScreenPoint(nx, ny) {
  const d = screen.getPrimaryDisplay();
  const x = d.bounds.x + Math.min(Math.max(nx, 0), 1) * (d.bounds.width - 1);
  const y = d.bounds.y + Math.min(Math.max(ny, 0), 1) * (d.bounds.height - 1);
  if (process.platform === 'win32') return screen.dipToScreenPoint({ x, y }); // pixel vật lý
  if (process.platform === 'darwin') return { x, y };                        // macOS dùng point
  return { x: x * d.scaleFactor, y: y * d.scaleFactor };
}

async function run(ev) {
  const { mouse, keyboard, Point } = nut;
  switch (ev.t) {
    case 'move': {
      const p = toScreenPoint(ev.x, ev.y);
      await mouse.setPosition(new Point(Math.round(p.x), Math.round(p.y)));
      break;
    }
    case 'down':
    case 'up': {
      if (typeof ev.x === 'number') {
        const p = toScreenPoint(ev.x, ev.y);
        await mouse.setPosition(new Point(Math.round(p.x), Math.round(p.y)));
      }
      const btn = toButton(ev.b);
      if (ev.t === 'down') { pressedButtons.add(btn); await mouse.pressButton(btn); }
      else { pressedButtons.delete(btn); await mouse.releaseButton(btn); }
      break;
    }
    case 'wheel': {
      const sy = Math.max(1, Math.round(Math.abs(ev.dy) / 100));
      const sx = Math.max(1, Math.round(Math.abs(ev.dx) / 100));
      if (ev.dy > 0) await mouse.scrollDown(sy);
      else if (ev.dy < 0) await mouse.scrollUp(sy);
      if (ev.dx > 0) await mouse.scrollRight(sx);
      else if (ev.dx < 0) await mouse.scrollLeft(sx);
      break;
    }
    case 'kd':
    case 'ku': {
      const key = toKey(ev.code);
      if (key === undefined) return;
      if (ev.t === 'kd') { pressedKeys.add(key); await keyboard.pressKey(key); }
      else { pressedKeys.delete(key); await keyboard.releaseKey(key); }
      break;
    }
  }
}

function handle(ev) {
  if (!nut || !ev || typeof ev.t !== 'string') return;
  queue = queue.then(() => run(ev)).catch((err) => console.warn('[input]', err.message));
}

// Nhả mọi phím/nút đang giữ (khi ngắt kết nối) để không bị "kẹt phím"
function releaseAll() {
  if (!nut) return;
  const keys = [...pressedKeys];
  const buttons = [...pressedButtons];
  pressedKeys.clear();
  pressedButtons.clear();
  queue = queue.then(async () => {
    for (const k of keys) await nut.keyboard.releaseKey(k);
    for (const b of buttons) await nut.mouse.releaseButton(b);
  }).catch(() => {});
}

function available() {
  return { ok: !!nut, error: loadError ? loadError.message : null };
}

module.exports = { handle, releaseAll, available };
