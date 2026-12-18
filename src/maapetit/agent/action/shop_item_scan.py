"""格连商店识别任务的 MaaFramework 自定义动作。

``tasks/ShopItemScan.json`` 通过 ``MaaPetit_ShopItemScan`` 节点把 ``steps``、
``pipeline_name`` 放进 ``custom_action_param``；本模块只负责
读取这些参数、调用 ``ShopItemScanRunner``，并把任务结果写入运行日志。
"""
from __future__ import annotations

from maa.custom_action import CustomAction

from maapetit.agent.client_config import parse_custom_param
from maapetit.agent.daily.runtime import Runtime
from maapetit.agent.registration import agent_action
from maapetit.agent.shop_item_scan import ShopItemScanRunner


@agent_action("maapetit.shop_item_scan")
class ShopItemScanAction(CustomAction):
    """执行格连商店物品识别流水线。"""

    def run(self, context, argv: CustomAction.RunArg) -> bool:
        """解析节点参数，运行识别流水线，最终只输出识别结果和上传状态。"""
        runtime = Runtime(context)
        try:
            # custom_action_param 由 common.json 的默认值和任务/选项覆盖合并而来。
            param = parse_custom_param(argv.custom_action_param)
            steps = param.get("steps")
            if not steps:
                # 该节点必须由任务配置提供步骤；缺少时直接失败，避免空跑。
                runtime.log("格连商店识别流水线缺少 steps 参数。")
                return False

            pipeline = ShopItemScanRunner(runtime, name="shop_item_scan")
            result = pipeline.run(steps)
            if result.failed:
                runtime.log(f"任务失败：{result.failure_reason}。")
                return False
            runtime.log("识别结果：" + (" / ".join(result.shop_items) or "（未识别到文字）"))
            return not result.stopped
        except (ValueError, TypeError, KeyError) as error:
            # 参数格式错误属于可预期的配置问题，记录后按动作失败返回，不抛异常穿透。
            runtime.log(f"格连商店识别流水线未执行：{error}")
            return False
