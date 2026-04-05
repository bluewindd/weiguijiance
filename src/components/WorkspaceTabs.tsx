type Workspace = "workspace" | "tasks" | "system";

type WorkspaceTabsProps = {
  active: Workspace;
  onChange: (next: Workspace) => void;
};

export function WorkspaceTabs({ active, onChange }: WorkspaceTabsProps) {
  return (
    <section className="workspace-tabs">
      <button type="button" className={active === "workspace" ? "tab-active" : ""} onClick={() => onChange("workspace")}>
        工作台
      </button>
      <button type="button" className={active === "tasks" ? "tab-active" : ""} onClick={() => onChange("tasks")}>
        任务中心
      </button>
      <button type="button" className={active === "system" ? "tab-active" : ""} onClick={() => onChange("system")}>
        系统中心
      </button>
    </section>
  );
}
