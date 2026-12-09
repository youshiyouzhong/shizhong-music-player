[Setup]
AppName=始终音乐
AppPublisher=youshiyouzhong
AppPublisherURL=https://github.com/youshiyouzhong/shizhong-music-player
AppVersion=0.4.1
WizardStyle=modern dynamic windows11
AppId={{41834333-04D1-4AE0-9501-F4FB4DBE245D}
DefaultDirName={autopf}\Shizhong
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\shizhong-music-player.exe
Compression=lzma2
SolidCompression=yes
OutputDir=Output
OutputBaseFilename=ShizhongSetup_x86_64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardSmallImageFile=SmallImage.png
WizardSmallImageFileDynamicDark=SmallImage.png
WizardImageFile=LargeImage.png
WizardImageFileDynamicDark=LargeImage.png
LicenseFile=LICENSE.txt
DisableWelcomePage=no

[Files]
Source: "..\..\target\release\shizhong-music-player.exe"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\始终音乐"; Filename: "{app}\shizhong-music-player.exe"
Name: "{autodesktop}\始终音乐"; Filename: "{app}\shizhong-music-player.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务"