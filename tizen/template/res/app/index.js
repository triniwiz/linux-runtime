const NUI = Tizen.NUI;
const { TextLabel } = NUI.BaseComponents;
const window = NUI.Window.Instance;
window.BackgroundColor = new NUI.Color(0.05, 0.07, 0.13, 1);

const label = new TextLabel("Hello from NativeScript");
label.PixelSize = 80;
label.TextColor = NUI.Color.White;
label.Position = new NUI.Position(120, 120);
window.Add(label);

const button = new NUI.Components.Button();
button.Text = "Press OK";
button.TextColor = NUI.Color.White;
button.BackgroundColor = new NUI.Color(0.23, 0.35, 0.98, 1);
button.Size = new NUI.Size(480, 130);
button.Position = new NUI.Position(120, 320);
button.Focusable = true;
window.Add(button);
NUI.FocusManager.Instance.SetCurrentFocusView(button);

let presses = 0;
button.Clicked = () => { label.Text = `Pressed ${++presses} time${presses === 1 ? "" : "s"}`; };

window.add_KeyEvent((sender, e) => {
  if (e.Key.State === 0 && /Back|Escape/.test(e.Key.KeyPressedName)) Tizen.Applications.Application.Current.Exit();
});
console.log(`running on ${process.platform} ${process.arch}`);
