#ifndef AppVersion
  #define AppVersion "0.4.2"
#endif
#ifndef StageDir
  #define StageDir "..\..\dist-installer"
#endif
#ifndef LicensePath
  #define LicensePath "..\..\LICENSE"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist-out"
#endif

[Setup]
AppId={{8C7E2B4A-5F19-4D63-9A2E-3B6D1E8F4C72}
AppName=AnchorGenius Crawl
AppVersion={#AppVersion}
AppVerName=AnchorGenius Crawl {#AppVersion}
AppPublisher=AnchorGenius
AppPublisherURL=https://anchorgenius.com
AppSupportURL=https://anchorgenius.com/docs/crawl
AppUpdatesURL=https://github.com/AnchorGenius/crawl/releases/latest
DefaultDirName={autopf}\AnchorGenius Crawl
DefaultGroupName=AnchorGenius Crawl
AllowNoIcons=yes
LicenseFile={#LicensePath}
OutputDir={#OutputDir}
OutputBaseFilename=AnchorGenius-Crawl-{#AppVersion}-x86_64-setup
SetupIconFile={#StageDir}\app-icon.ico
UninstallDisplayIcon={app}\ag-crawl-rune.exe
UninstallDisplayName=AnchorGenius Crawl
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ChangesEnvironment=yes
CloseApplications=yes
DisableProgramGroupPage=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Additional shortcuts:"
Name: "addtopath"; Description: "Add ag-crawl CLI to &PATH"; GroupDescription: "Command-line tools:"

[Files]
Source: "{#StageDir}\ag-crawl-rune.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\ag-crawl.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\app-icon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\AnchorGenius Crawl"; Filename: "{app}\ag-crawl-rune.exe"; IconFilename: "{app}\app-icon.ico"; Comment: "Local-first SEO crawler and Sounding Desk"
Name: "{autodesktop}\AnchorGenius Crawl"; Filename: "{app}\ag-crawl-rune.exe"; IconFilename: "{app}\app-icon.ico"; Tasks: desktopicon; Comment: "Local-first SEO crawler and Sounding Desk"

[Run]
Filename: "{app}\ag-crawl-rune.exe"; Description: "Launch AnchorGenius Crawl"; Flags: nowait postinstall skipifsilent

[Code]
const
  EnvKeyHKCU = 'Environment';
  EnvKeyHKLM = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

function EnvRootKey: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvSubKey: String;
begin
  if IsAdminInstallMode then
    Result := EnvKeyHKLM
  else
    Result := EnvKeyHKCU;
end;

function NormalizePathEntry(const S: String): String;
begin
  Result := Lowercase(Trim(S));
  while (Length(Result) > 1) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
end;

procedure AddDirToPath(const Dir: String);
var
  OrigPath, Target, Entry, Remaining: String;
  SepPos: Integer;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', OrigPath) then
    OrigPath := '';
  Target := NormalizePathEntry(Dir);
  Remaining := OrigPath;
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos = 0 then
    begin
      Entry := Remaining;
      Remaining := '';
    end
    else
    begin
      Entry := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end;
    if NormalizePathEntry(Entry) = Target then
      Exit;
  end;
  if (OrigPath <> '') and (OrigPath[Length(OrigPath)] <> ';') then
    OrigPath := OrigPath + ';';
  RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', OrigPath + Dir);
end;

procedure RemoveDirFromPath(const Dir: String);
var
  OrigPath, NewPath, Target, Entry, Remaining: String;
  SepPos: Integer;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', OrigPath) then
    Exit;
  Target := NormalizePathEntry(Dir);
  NewPath := '';
  Remaining := OrigPath;
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos = 0 then
    begin
      Entry := Remaining;
      Remaining := '';
    end
    else
    begin
      Entry := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end;
    if (Trim(Entry) <> '') and (NormalizePathEntry(Entry) <> Target) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Entry;
    end;
  end;
  if NewPath <> OrigPath then
    RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddDirToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveDirFromPath(ExpandConstant('{app}'));
end;
