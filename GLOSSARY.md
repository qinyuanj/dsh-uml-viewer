# UML viewer

本表定义产品的受控词汇。每条以英文 canonical term 开头，括号内为中文受控用语，两者同形时只写一次；代码、测试、Issue 与提案使用英文，中文 UI 使用中文。_Avoid_ 只记录易混淆的叫法。

## 架构与模型

**policy**: 声明项目架构意图的输入，包含源码命名空间结构，以及可选的外来包、架构级别、依赖边调整与提案。

**IR**: 由 policy 与源码生成的图拓扑（命名空间树、类与关系），不含质量测量。

**scanner（扫描器）**: 按语言从源码识别类与关系的语言视角；架构分组仍由 policy 定义。
_Avoid_: parser, 语言图

**namespace tree（命名空间树）**: 按源码命名空间嵌套形成的默认组件树；policy 前缀之后的每个点分隔段为一级。

**component（组件）**: 图中的命名空间分组或提案分组；**Layer** 是其同义词，不是独立层级。
_Avoid_: 包（指命名空间分组时）

**source diagram（源码图）**: 按源码命名空间树得到的图，不含提案分组。
_Avoid_: real diagram, 真实图

**proposal（提案）**: policy 中独立于源码结构的具名分组视图，与源码图并列。
_Avoid_: 方案

**foreign package（外来包）**: policy 显式声明的项目外库，不参与项目质量评价；未声明的外部依赖不上图。

**architectural level（架构级别）**: Clean Architecture 的内／外层级，0 为最内层、数值越大越靠外，用于判定依赖方向，与命名空间深度和视觉排列无关。

**violating dependency（违规依赖）**: 从内层指向外层的依赖；同级别依赖不违规。

## 图与交互

**class box（类框）** / **component box（组件框）**: 分别表示项目类（或模块）与可下钻组件的图节点。

**dependency port（依赖端口）**: 标示当前视图之外项目代码传入或传出依赖的节点附着标记；不用于外来包。

**architecture layer layout（架构层布局）**: 当视图存在 architectural level 时采用的纵向分层排布，外层在上、内层在下，使正常依赖朝下、violating dependency 朝上；同一层级仅在过宽时于自身层内折行，不与其他层级混排。

**layer band（层带）**: 架构层布局中承载单个 architectural level 全部组件（含同层孤立组件）的水平区域，以及最内层下方专用于 foreign package 的水平区域。

**layer separator（层分隔线）**: 视图包含两个及以上 architectural level 时，在各层级 layer band 上沿标示边界与层名的非交互装饰元素。

**declutter mode（精简模式）**: 面板顶栏互斥切换的图显示精简模式组，用于逐步隐藏关系连线或细节。
_Avoid_: 箭头模式, 精简依赖标记（指整个模式组时）

**compact dependency indicator（精简依赖标记）**: 隐藏箭头模式下替代完整连线、标示类框存在传入或传出依赖的紧凑标记。

**dependency chain（依赖链）**: 从选中类沿出向依赖可达的全部类及依赖边。

**class card（类卡片）**: 展示单个类的成员、关系、所属组件与质量详情的卡片。

**source window（源码窗口）**: 从类卡片成员打开的源码视图，直接定位到该成员的声明行。

**hide（隐藏）**: 将元素排除在当前源码图或提案视图之外的操作。
_Avoid_: omit（作为 UI 用语时）

## 质量

**quality overlay（质量叠加）**: 将 CRAP、coverage 与 mutation 快照按命名空间和类关联到 IR 后形成的质量视图；重复结构作为独立附加信息叠加。

**quality color（质量色）**: 类或组件的红—绿质量填充色，综合反映 CRAP 风险与 mutation 得分；组件聚合其成员的质量。

**CRAP**: Change Risk Anti-Patterns，结合圈复杂度与测试覆盖不足程度的风险分值，越低越好。

**no data（无数据）**: 类缺少 CRAP 或 mutation 任一输入的状态，按最差质量等级标红显示且不隐藏。

**duplicate structure（重复结构）**: 代码重复检测发现的相似函数配对，作为质量评价之外的附加标记，不影响质量色或质量得分。

**duplicate cluster（重复簇）**: 由重复结构配对连通形成的相似函数分组。

**unmeasured（未测量）**: 重复结构数据缺失或未关联到某类的状态，不表示无重复，也不影响质量色。
_Avoid_: no data（用于重复结构时）

**measured scope（测量范围）**: 质量工具共同作用的项目待测源码集合，由项目质量配置声明。
_Avoid_: business scope, 业务范围

## 协作

**discussion context（讨论上下文）**: 当前与 companion 讨论的源码图或提案，仅在切换视图时改变。

**companion**: 与 viewer 面板绑定的 DeepSeek Harness 会话，负责处理面板请求并驱动质量分析与图展示。

**viewer panel（viewer 面板）**: 与 companion 对话并排展示架构图的界面区域；一个面板归属一个会话，展示该会话工作目录的项目。

**panel request（面板请求）**: 用户在 viewer 面板中触发、以可见对话消息提交给 companion 的操作请求。
