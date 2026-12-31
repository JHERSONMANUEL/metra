; Metra Windows Installer (Inno Setup 6)
; Empaqueta metra.exe en un instalador unico de alta compresion (LZMA2 Ultra64 solid).

#ifndef MyAppVersion
  #define MyAppVersion "2026.0.14"
#endif
#ifndef SourceDir
  #define SourceDir "..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif

[Setup]
AppId={{7B2E4D19-8C3A-4F6E-9A1D-5E2B8F4C109A}
AppName=Metra
AppVersion={#MyAppVersion}
AppVerName=Metra {#MyAppVersion}
AppPublisher=JHERSON
DefaultDirName={localappdata}\Metra
DefaultGroupName=Metra
DisableProgramGroupPage=yes
; Instalacion por usuario, sin pedir permisos de administrador.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=Metra-Setup-{#MyAppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\assets\metra-icono-pro2\metra.ico
UninstallDisplayIcon={app}\metra.exe

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "Crear acceso directo en el Escritorio"; GroupDescription: "Accesos directos:"

[Files]
Source: "{#SourceDir}\metra.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Metra"; Filename: "{app}\metra.exe"
Name: "{autodesktop}\Metra"; Filename: "{app}\metra.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\metra.exe"; Description: "Abrir Metra al finalizar"; Flags: nowait postinstall skipifsilent
