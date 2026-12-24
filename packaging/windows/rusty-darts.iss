; Rusty Darts installer for Windows (Inno Setup 6.6 or later).
;
; Build the portable folder first, then compile:
;
;   cargo xtask dist --voices <packs>
;   ISCC.exe /DAppVersion=0.1.0 ^
;            /DDistDir=..\..\dist\rusty-darts-0.1.0-windows-x86_64 ^
;            /DOutputDir=..\..\dist packaging\windows\rusty-darts.iss
;
; The release workflow (.github/workflows/release.yml) does exactly this,
; with the version from `cargo xtask version` (Cargo.toml).
;
; Paths below are relative to this file.

#ifndef AppVersion
  #error Pass the version: ISCC /DAppVersion=x.y.z
#endif
#ifndef DistDir
  #error Pass the dist folder: ISCC /DDistDir=path\to\rusty-darts-x.y.z-windows-x86_64
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

#define AppName "Rusty Darts"
#define AppExe "rusty-darts.exe"
; The user data folder the app uses (darts-paths): %APPDATA%\rusty-darts.
#define DataDir "{userappdata}\rusty-darts"

[Setup]
; Never change AppId: Windows uses it to find an existing installation.
AppId={{82324E7E-C3F2-41E1-ACCC-45820D11B415}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Rusty Darts
AppPublisherURL=https://github.com/thevidko/rusty-darts
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}

; Per-user install by default (no administrator rights needed). The first
; page lets the user choose an install for all users instead, which asks
; for elevation. {autopf} is %LOCALAPPDATA%\Programs per user and
; Program Files for all users. An automatic update passes /CURRENTUSER or
; /ALLUSERS to match the existing install; /ALLUSERS shows a UAC prompt.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
UsePreviousAppDir=yes

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

; LICENSE.md: the app's own licence (code MIT OR Apache-2.0, name and
; artwork reserved). THIRD_PARTY.md: every bundled model, voice, font and
; library with its licence; the full texts are installed in licenses\.
LicenseFile={#DistDir}\LICENSE.md
InfoBeforeFile={#DistDir}\THIRD_PARTY.md

; The user's artwork. Setup picks the file that best fits the DPI.
SetupIconFile=rusty-darts.ico
WizardStyle=modern
WizardImageFile=art\installer-side-202x386.png,art\installer-side-336x643.png,art\installer-side-534x1022.png
WizardSmallImageFile=art\installer-icon-58.png,art\installer-icon-97.png,art\installer-icon-159.png
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}

OutputDir={#OutputDir}
OutputBaseFilename=rusty-darts-{#AppVersion}-windows-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#DistDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; A normal install: the "Launch Rusty Darts" checkbox on the last page.
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; An automatic update: the app runs this installer with /VERYSILENT
; /AUTOUPDATE=1 (crates/update) and exits; start the new version when the
; files are in place. runasoriginaluser: not elevated, even when an
; all-users update asked for administrator rights.
Filename: "{app}\{#AppExe}"; Flags: nowait skipifnotsilent runasoriginaluser; Check: IsAutoUpdate

[Code]
// True when the app started this installer for an automatic update.
function IsAutoUpdate: Boolean;
begin
  Result := ExpandConstant('{param:AUTOUPDATE|0}') = '1';
end;

// Uninstall keeps the user's data (matches, statistics, players, settings,
// downloaded speech models, own voice packs) unless the user says
// otherwise. The question defaults to "No" and is never asked in a silent
// uninstall.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  if CurUninstallStep <> usPostUninstall then
    exit;
  Data := ExpandConstant('{#DataDir}');
  if UninstallSilent or not DirExists(Data) then
    exit;
  if MsgBox('Also delete your Rusty Darts data?' + #13#10#13#10 +
            'This removes your matches, statistics, players, settings, ' +
            'downloaded speech models and your own voice packs in:' + #13#10 +
            Data + #13#10#13#10 +
            'Choose No to keep them for a later installation.',
            mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
  begin
    if not DelTree(Data, True, True, True) then
      MsgBox('Some files in ' + Data + ' could not be deleted.', mbError, MB_OK);
  end;
end;
