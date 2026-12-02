; Inno Setup script for TetherKVM.
; Build: iscc /DAppVersion=0.1.0 /DArch=x64 /DSourceDir=<dir with exe> /DOutputDir=<out> tetherkvm.iss
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef SourceDir
  #define SourceDir "."
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
AppId={{846D9CC1-F71E-4A6A-8E63-EC2503614055}
AppName=TetherKVM
AppVersion={#AppVersion}
AppPublisher=TetherKVM contributors
AppPublisherURL=https://github.com/palermostest25/TetherKVM
DefaultDirName={autopf}\TetherKVM
DefaultGroupName=TetherKVM
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=TetherKVM-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile=..\..\app\assets\icon.ico
UninstallDisplayIcon={app}\tetherkvm.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\..\LICENSE
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Files]
Source: "{#SourceDir}\tetherkvm.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD_PARTY_LICENSES_FULL.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\README.txt"; DestDir: "{app}"; Flags: ignoreversion isreadme

[Icons]
Name: "{autoprograms}\TetherKVM"; Filename: "{app}\tetherkvm.exe"
Name: "{autodesktop}\TetherKVM"; Filename: "{app}\tetherkvm.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\tetherkvm.exe"; Description: "{cm:LaunchProgram,TetherKVM}"; Flags: nowait postinstall skipifsilent

; Settings live in %APPDATA%\TetherKVM\config and are kept on uninstall
; so a reinstall remembers your devices. Delete that folder to remove them.
