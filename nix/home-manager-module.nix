{ config, lib, pkgs, ... }:

with lib;

let
  cfg = config.programs.cyber-note;
in {
  options.programs.cyber-note = {
    enable = mkEnableOption "Cyber-NOte (a) 密碼學安全筆記與雲端同步系統 (Home Manager 使用者級整合)";

    package = mkOption {
      type = types.package;
      default = pkgs.cyber-note or (pkgs.callPackage ./package.nix { });
      defaultText = literalExpression "pkgs.cyber-note";
      description = "安裝的 Cyber-NOte 軟體包。";
    };

    noteDir = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "選填：設定預設機密筆記存儲目錄 (對應環境變數 A_NOTE_DIR)。";
    };

    gpgKey = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "選填：設定預設鎖定之 GPG 金鑰指紋或 ID (對應環境變數 A_GPG_KEY，嚴禁 SSH 金鑰)。";
    };

    gistId = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "選填：設定預設雲端 Gist 倉庫 ID (對應環境變數 A_GIST_ID)。";
    };

    enableBashIntegration = mkOption {
      type = types.bool;
      default = true;
      description = "是否為 Bash 自動建立 cn (Cyber-NOte) 快捷別名。";
    };

    enableZshIntegration = mkOption {
      type = types.bool;
      default = true;
      description = "是否為 Zsh 自動建立 cn (Cyber-NOte) 快捷別名。";
    };

    enableFishIntegration = mkOption {
      type = types.bool;
      default = true;
      description = "是否為 Fish 自動建立 cn (Cyber-NOte) 快捷別名。";
    };
  };

  config = mkIf cfg.enable {
    # 注入使用者本機 PATH
    home.packages = [ cfg.package ];

    # 可選的聲明式環境變數設定
    home.sessionVariables =
      optionalAttrs (cfg.noteDir != null) { A_NOTE_DIR = cfg.noteDir; }
      // optionalAttrs (cfg.gpgKey != null) { A_GPG_KEY = cfg.gpgKey; }
      // optionalAttrs (cfg.gistId != null) { A_GIST_ID = cfg.gistId; };

    programs.bash.shellAliases = mkIf cfg.enableBashIntegration {
      cn = "a";
    };

    programs.zsh.shellAliases = mkIf cfg.enableZshIntegration {
      cn = "a";
    };

    programs.fish.shellAliases = mkIf cfg.enableFishIntegration {
      cn = "a";
    };
  };
}
