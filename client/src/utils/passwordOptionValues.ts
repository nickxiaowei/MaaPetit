import type {
  InputItem,
  OptionDefinition,
  OptionValue,
} from '@/types/interface';
import { buildInputSecretKey, decryptSecret, encryptSecret } from '@/utils/secretCrypto';

export function isPasswordInput(input: InputItem): boolean {
  return input.password === true;
}

function getInputOptionDef(
  optionKey: string,
  allOptions: Record<string, OptionDefinition>,
): Extract<OptionDefinition, { type: 'input' }> | null {
  const def = allOptions[optionKey];
  return def?.type === 'input' ? def : null;
}

/** 加载配置后：将 encryptedValues 解密到 values（运行时明文）。 */
export function decryptPasswordOptionValues(
  optionValues: Record<string, OptionValue>,
  allOptions: Record<string, OptionDefinition>,
  projectName?: string,
): Record<string, OptionValue> {
  const result: Record<string, OptionValue> = {};
  for (const [optionKey, value] of Object.entries(optionValues)) {
    if (value.type !== 'input') {
      result[optionKey] = value;
      continue;
    }
    const optionDef = getInputOptionDef(optionKey, allOptions);
    if (!optionDef) {
      result[optionKey] = value;
      continue;
    }
    const values = { ...value.values };
    const encryptedValues = value.encryptedValues ? { ...value.encryptedValues } : undefined;
    for (const input of optionDef.inputs) {
      if (!isPasswordInput(input)) continue;
      const enc = encryptedValues?.[input.name];
      if (enc) {
        values[input.name] = decryptSecret(
          enc,
          buildInputSecretKey(projectName, optionKey, input.name),
        );
      }
      // 兼容旧配置：values 中仍有明文时保留，下次保存会迁移为 encryptedValues
    }
    result[optionKey] = {
      type: 'input',
      values,
      ...(encryptedValues ? { encryptedValues } : {}),
    };
  }
  return result;
}

/** 持久化前：password 字段加密写入 encryptedValues，values 中对应键置空。 */
export function encryptPasswordOptionValues(
  optionValues: Record<string, OptionValue>,
  allOptions: Record<string, OptionDefinition>,
  projectName?: string,
): Record<string, OptionValue> {
  const result: Record<string, OptionValue> = {};
  for (const [optionKey, value] of Object.entries(optionValues)) {
    if (value.type !== 'input') {
      result[optionKey] = value;
      continue;
    }
    const optionDef = getInputOptionDef(optionKey, allOptions);
    if (!optionDef) {
      result[optionKey] = value;
      continue;
    }
    const values = { ...value.values };
    const encryptedValues: Record<string, string> = { ...(value.encryptedValues ?? {}) };
    for (const input of optionDef.inputs) {
      if (!isPasswordInput(input)) continue;
      const plain = values[input.name] ?? '';
      if (plain) {
        encryptedValues[input.name] = encryptSecret(
          plain,
          buildInputSecretKey(projectName, optionKey, input.name),
        );
      } else {
        delete encryptedValues[input.name];
      }
      values[input.name] = '';
    }
    const hasEncrypted = Object.keys(encryptedValues).length > 0;
    result[optionKey] = {
      type: 'input',
      values,
      ...(hasEncrypted ? { encryptedValues } : {}),
    };
  }
  return result;
}
